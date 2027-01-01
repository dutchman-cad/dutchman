//! 3D sketches: their curves in space and their constraints, as `sketches_3d`.
//!
//! A 3D sketch has no plane, so it is not in `sketches`, and its step is `sketch_3d` instead of
//! `sketch`. Anything that points to a sketch by id and reads it as a flat one (a splitting tool, a
//! section) refuses a 3D sketch here, so it stays `unread` instead of naming an id the reader can't
//! find in `sketches`. A path, and the profile of an extrusion in a stated plane, have a kind of
//! their own for it, `curves_3d`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::super::json::{kind, payload, rows, text};
use super::geometry::{self, field3, number, P3};
use super::{chain, Source, Values};

/// Whether the design has a 3D sketch of this id.
pub(super) fn is_3d(source: &Source<'_>, id: &str) -> bool {
    rows(source.design, "spatial_sketches").any(|row| text(row, "id") == Some(id))
}

/// Refuses a use of a sketch that is a 3D one. `what` is what the step would use it as.
pub(super) fn refuse(source: &Source<'_>, sketch: Option<&str>, what: &str) -> Result<(), String> {
    match sketch {
        Some(id) if is_3d(source, id) => Err(format!(
            "it uses a 3D sketch as {what}, which dutchman.history/1 does not describe yet"
        )),
        _ => Ok(()),
    }
}

/// The shapes of some curves of a 3D sketch, when the document hands every one of them over with its
/// shape. `what` is what the step uses them as.
pub(super) fn described(
    source: &Source<'_>,
    sketch: &str,
    curves: &[&str],
    what: &str,
) -> Result<Vec<Value>, String> {
    if curves.is_empty() || !source.space.sketches.contains_key(sketch) {
        return Err(format!(
            "its {what} names curves of a 3D sketch that is not handed over"
        ));
    }
    curves
        .iter()
        .map(|id| {
            let row = source
                .space
                .curves
                .get(id)
                .filter(|row| text(row, "sketch") == Some(sketch))
                .ok_or_else(|| format!("its {what} names a curve its 3D sketch does not hold"))?;
            let shape = curve(row.get("geometry").unwrap_or(&Value::Null));
            match text(&shape, "kind") {
                Some("unread") | None => Err(format!(
                    "its {what} uses a curve of a 3D sketch whose shape is not known"
                )),
                Some("point") => Err(format!(
                    "its {what} names a point of a 3D sketch as a curve"
                )),
                Some(_) => Ok(shape),
            }
        })
        .collect()
}

/// The stated plane and curves that an extrusion takes from a 3D sketch. The projection keeps them
/// as a profile of that sketch and gives its position.
fn profile_row<'a>(source: &Source<'a>, value: &Value) -> Option<(&'a str, &'a Value)> {
    let [at] = value.get("profiles")?.as_array()?.as_slice() else {
        return None;
    };
    let at = usize::try_from(at.as_u64()?).ok()?;
    let (sketch, row) = source
        .space
        .sketches
        .get_key_value(text(value, "sketch")?)?;
    Some((*sketch, row.get("profiles")?.get(at)?))
}

/// The curves of a 3D sketch as a profile, in the plane that the source states for it.
pub(super) fn profile(source: &Source<'_>, value: &Value) -> Result<Value, String> {
    let (sketch, row) =
        profile_row(source, value).ok_or("its profile in a 3D sketch is not handed over")?;
    let plane =
        geometry::frame(row).ok_or("the plane of its profile in a 3D sketch is not resolved")?;
    let (origin, normal) = field3(&plane, "origin")
        .zip(field3(&plane, "normal"))
        .ok_or("the plane of its profile in a 3D sketch is not resolved")?;
    let curves = rows(row, "boundary")
        .map(|edge| text(edge, "entity"))
        .collect::<Option<Vec<_>>>()
        .ok_or("its profile names a curve that is not readable")?;
    for shape in described(source, sketch, &curves, "profile")? {
        match chain::lies_in(&shape, origin, normal) {
            Some(true) => {}
            Some(false) => {
                return Err(
                    "a curve of its profile in a 3D sketch does not lie in the plane the file \
                    states for the profile"
                        .to_owned(),
                )
            }
            None => {
                return Err(
                    "its profile uses a curve of a 3D sketch whose course is not known".to_owned(),
                )
            }
        }
    }
    Ok(json!({"kind": "curves_3d", "sketch": sketch, "curves": curves, "plane": plane}))
}

/// The normal of the plane that the source states for a profile in a 3D sketch.
pub(super) fn profile_normal(source: &Source<'_>, profile: &Value) -> Option<P3> {
    if kind(profile) != Some("spatial_sketch_profiles") {
        return None;
    }
    let (_, row) = profile_row(source, payload(profile))?;
    field3(row, "normal")
}

/// The step that carries a 3D sketch. `value` is the projected step's payload.
pub(super) fn step(source: &Source<'_>, value: &Value) -> Result<Value, String> {
    text(value, "sketch")
        .filter(|sketch| is_3d(source, sketch))
        .map(|sketch| json!({"kind": "sketch_3d", "sketch": sketch}))
        .ok_or_else(|| "its 3D sketch is not resolved".to_owned())
}

/// One curve in space, from the `geometry` of a projected spatial sketch entity. Lengths are in
/// mm and angles in radians. `from` and `to` of an arc mean what they mean for a flat one, around
/// the `axis` and from the `x_axis`. A form we can't describe is `unread` with its reason.
pub(super) fn curve(shape: &Value) -> Value {
    let label = kind(shape).unwrap_or("unknown");
    let point = |key: &str| field3(shape, key);
    let size = |key: &str| number(shape, key);
    let read = match label {
        "point" => point("position").map(|at| json!({"kind": "point", "at": at})),
        "line" => point("start")
            .zip(point("end"))
            .map(|(start, end)| json!({"kind": "line", "start": start, "end": end})),
        "circle" => (|| {
            let mut out = json!({"kind": "circle", "center": point("center")?,
                "axis": point("normal")?, "radius": size("radius")?});
            // A circle drawn free has no starting direction.
            if shape
                .get("reference_direction")
                .is_some_and(|stated| !stated.is_null())
            {
                out.as_object_mut()?
                    .insert("x_axis".into(), json!(point("reference_direction")?));
            }
            Some(out)
        })(),
        "arc" => (|| {
            let (start, end) = (size("start_angle")?, size("end_angle")?);
            let mut out = json!({"kind": "arc", "center": point("center")?,
                "axis": point("normal")?, "x_axis": point("reference_direction")?,
                "radius": size("radius")?});
            let fields = out.as_object_mut()?;
            // The end is the first turn past the start, so `from` is always below `to`.
            let span = end - start;
            if (span - std::f64::consts::TAU).abs() <= 1e-9 {
                fields.insert("kind".into(), json!("circle"));
                return Some(out);
            }
            let turn = span.rem_euclid(std::f64::consts::TAU);
            // Equal ends could be a full turn or nothing.
            if turn <= 1e-9 {
                return None;
            }
            fields.insert("from".into(), json!(start));
            fields.insert("to".into(), json!(start + turn));
            Some(out)
        })(),
        "nurbs" => shape
            .get("curve")
            .and_then(|curve| geometry::spline(curve, geometry::space_pole)),
        "native" => {
            let named = text(shape, "native_kind").unwrap_or("native");
            return json!({"kind": "unread", "source_kind": named,
                "reason": "the file names this curve by the source's own kind and states no solved shape for it"});
        }
        "not_carried" => {
            let why = text(shape, "why").unwrap_or("the curve could not be read");
            return json!({"kind": "unread", "source_kind": label, "reason": why});
        }
        _ => {
            return json!({"kind": "unread", "source_kind": label,
                "reason": "dutchman.history/1 has no description for this kind of 3D curve yet"})
        }
    };
    read.unwrap_or_else(|| {
        json!({"kind": "unread", "source_kind": label,
            "reason": "the curve is not stated completely enough to describe it"})
    })
}

/// A constraint or dimension of a 3D sketch, from a projected row.
fn constraint(design: &Value, values: &Values<'_>, row: &Value) -> Value {
    let rule = row.get("definition").unwrap_or(&Value::Null);
    let native = text(rule, "kind");
    let on: Vec<Value> = ["entity", "first", "second"]
        .into_iter()
        .filter_map(|key| text(rule, key))
        .map(|id| json!({"curve": id}))
        .collect();
    let mut out = Map::new();
    out.insert("id".into(), row.get("id").cloned().unwrap_or(Value::Null));
    let mut parameter = None;
    match native {
        // A relation the row could not read keeps its kind and names no curves.
        Some(name @ ("coincident" | "parallel" | "perpendicular" | "collinear" | "tangent"))
            if on.len() == 2 =>
        {
            out.insert("kind".into(), json!(name));
        }
        Some("line_length") => {
            out.insert("kind".into(), json!("length"));
            parameter = text(rule, "parameter");
        }
        Some("point_distance") => {
            out.insert("kind".into(), json!("distance"));
            parameter = text(rule, "parameter");
        }
        Some("parallel_to_direction") => match field3(rule, "direction") {
            Some(direction) => {
                out.insert("kind".into(), json!("parallel_to_direction"));
                out.insert("direction".into(), json!(direction));
            }
            None => {
                out.insert("kind".into(), json!("unread"));
                out.insert("source_kind".into(), json!("parallel_to_direction"));
            }
        },
        other => {
            out.insert("kind".into(), json!("unread"));
            out.insert("source_kind".into(), json!(other.unwrap_or("unknown")));
        }
    }
    out.insert("on".into(), json!(on));
    if let Some(id) = parameter {
        if let Some(number) = values.get(id) {
            let stated = json!({"kind": "parameter", "value": id});
            let mut value = super::dimension(values, *number, "mm", Some(&stated));
            // A dimension of zero still belongs to its parameter.
            if let Some(fields) = value.as_object_mut() {
                fields.insert("parameter".into(), json!(id));
            }
            out.insert("value".into(), value);
        }
        let driven = rows(design, "parameters")
            .find(|row| text(row, "id") == Some(id))
            .is_some_and(|row| {
                row.pointer("/definition/kind").and_then(Value::as_str) == Some("driven")
            });
        out.insert("drives".into(), json!(!driven));
    }
    if let Some(name) = text(row, "name") {
        out.insert("name".into(), json!(name));
    }
    if row.get("active").and_then(Value::as_bool) == Some(false) {
        out.insert("active".into(), json!(false));
    }
    Value::Object(out)
}

/// The 3D sketches, with the step that carries each. Left out of the document when there are none.
pub(super) fn sketch_rows(
    steps: &[Value],
    design: &Value,
    values: &Values<'_>,
    projected: &Value,
) -> Vec<Value> {
    // The projection reads a curve whose role the source leaves open as an ordinary one or as a
    // helper. Here it stays open.
    let stated: BTreeMap<&str, bool> = rows(design, "spatial_sketch_entities")
        .filter_map(|row| {
            Some((
                text(row, "id")?,
                row.get("construction").and_then(Value::as_bool)?,
            ))
        })
        .collect();
    let included: BTreeSet<&str> = rows(design, "spatial_sketch_entities")
        .filter(|row| {
            row.pointer("/definition/value/form/value/mode/kind")
                .and_then(Value::as_str)
                == Some("include")
        })
        .filter_map(|row| text(row, "id"))
        .collect();
    let mut curves: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for row in rows(projected, "spatial_sketch_entities") {
        let (Some(sketch), Some(id)) = (text(row, "sketch"), text(row, "id")) else {
            continue;
        };
        let mut read = curve(row.get("geometry").unwrap_or(&Value::Null));
        if let Some(fields) = read.as_object_mut() {
            fields.insert("id".into(), json!(id));
            fields.insert("construction".into(), json!(stated.get(id)));
            // A point that is the start, end, or center of another curve.
            let roles: Vec<Value> = rows(row, "design_roles")
                .filter_map(|role| {
                    let named = role.pointer("/role/kind").and_then(Value::as_str)?;
                    Some(json!({"curve": text(role, "of")?, "as": named}))
                })
                .collect();
            if !roles.is_empty() {
                fields.insert("roles".into(), json!(roles));
            }
            // The solved shape is handed over, not the curves it was included from.
            if included.contains(id) {
                fields.insert("derived".into(), json!("include"));
            }
        }
        curves.entry(sketch).or_default().push(read);
    }
    let mut constraints: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for row in rows(projected, "spatial_sketch_constraints") {
        if let Some(sketch) = text(row, "sketch") {
            constraints
                .entry(sketch)
                .or_default()
                .push(constraint(design, values, row));
        }
    }
    let carriers: BTreeMap<&str, &str> = steps
        .iter()
        .filter(|step| step.pointer("/operation/kind").and_then(Value::as_str) == Some("sketch_3d"))
        .filter_map(|step| {
            Some((
                step.pointer("/operation/sketch")?.as_str()?,
                text(step, "id")?,
            ))
        })
        .collect();
    rows(projected, "spatial_sketches")
        .filter_map(|row| {
            let id = text(row, "id")?;
            let mut out = Map::new();
            out.insert("id".into(), json!(id));
            if let Some(name) = text(row, "name") {
                out.insert("name".into(), json!(name));
            }
            if let Some(step) = carriers.get(id) {
                out.insert("step".into(), json!(step));
            }
            out.insert(
                "curves".into(),
                json!(curves.remove(id).unwrap_or_default()),
            );
            out.insert(
                "constraints".into(),
                json!(constraints.remove(id).unwrap_or_default()),
            );
            Some(Value::Object(out))
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::Plan;
    use super::*;

    fn plan() -> Plan<'static> {
        super::super::bare_plan()
    }

    fn with_source<T>(design: &Value, run: impl FnOnce(&Source<'_>) -> T) -> T {
        let plan = plan();
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| false;
        let source = Source {
            space: super::super::Space::default(),
            design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        run(&source)
    }

    fn at(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    #[test]
    fn each_form_of_curve_in_space_is_described_or_unread_with_a_reason() {
        let tau = std::f64::consts::TAU;
        assert_eq!(
            curve(&json!({"kind":"point","position":at(1.0,2.0,3.0)})),
            json!({"kind":"point","at":[1.0,2.0,3.0]})
        );
        assert_eq!(
            curve(&json!({"kind":"line","start":at(0.0,0.0,0.0),"end":at(1.0,2.0,3.0)})),
            json!({"kind":"line","start":[0.0,0.0,0.0],"end":[1.0,2.0,3.0]})
        );
        // A circle drawn free has no x axis.
        let free = json!({"kind":"circle","center":at(1.0,0.0,0.0),
            "normal":at(0.0,0.0,1.0),"radius":2.0});
        assert_eq!(
            curve(&free),
            json!({"kind":"circle","center":[1.0,0.0,0.0],"axis":[0.0,0.0,1.0],"radius":2.0})
        );
        let arc = |start: f64, end: f64| {
            json!({"kind":"arc","center":at(0.0,0.0,0.0),"normal":at(0.0,0.0,1.0),
                "radius":2.0,"reference_direction":at(1.0,0.0,0.0),
                "start_angle":start,"end_angle":end})
        };
        let read = curve(&arc(1.0, 2.5));
        assert_eq!(read["kind"], "arc");
        assert_eq!(read["x_axis"], json!([1.0, 0.0, 0.0]));
        assert_eq!(
            (read["from"].clone(), read["to"].clone()),
            (json!(1.0), json!(2.5))
        );
        // An arc that crosses the x axis goes on past a turn, and `from` stays below `to`.
        let read = curve(&arc(5.0, 1.0));
        let (from, to) = (read["from"].as_f64().unwrap(), read["to"].as_f64().unwrap());
        assert!((from - 5.0).abs() < 1e-12 && (to - (1.0 + tau)).abs() < 1e-12);
        // A whole turn is a circle, and equal ends could be a turn or nothing.
        let read = curve(&arc(0.0, tau));
        assert_eq!(read["kind"], "circle");
        assert!(read.get("from").is_none());
        let read = curve(&arc(1.0, 1.0));
        assert_eq!(read["kind"], "unread");
        assert!(read["reason"].is_string());
    }

    #[test]
    fn a_spline_keeps_its_knots_and_poles_and_a_native_curve_is_unread_in_place() {
        let spline = curve(&json!({"kind":"nurbs","curve":{"degree":1,
            "knots":[0.0,0.0,1.0,1.0],"periodic":false,
            "poles":{"kind":"plain","points":[at(0.0,0.0,0.0),at(1.0,1.0,1.0)]}}}));
        assert_eq!(spline["kind"], "spline");
        assert_eq!(spline["poles"], json!([[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]]));
        assert_eq!(spline["knots"], json!([0.0, 0.0, 1.0, 1.0]));
        let native = curve(&json!({"kind":"native","native_kind":"Helix"}));
        assert_eq!(native["kind"], "unread");
        assert_eq!(native["source_kind"], "Helix");
        assert!(native["reason"].is_string());
        let other = curve(&json!({"kind":"ellipse"}));
        assert_eq!(other["kind"], "unread");
        assert_eq!(other["source_kind"], "ellipse");
        assert_eq!(
            curve(&json!({"kind":"line","start":at(0.0,0.0,0.0)}))["kind"],
            "unread"
        );
    }

    fn projected() -> Value {
        json!({"spatial_sketches":[{"id":"s","name":"Path"}],
            "spatial_sketch_entities":[
                {"id":"a","sketch":"s","construction":false,
                 "geometry":{"kind":"line","start":at(0.0,0.0,0.0),"end":at(1.0,0.0,0.0)}},
                {"id":"b","sketch":"s","construction":false,
                 "geometry":{"kind":"point","position":at(1.0,0.0,0.0)},
                 "design_roles":[{"of":"a","role":{"kind":"end"}}]},
                {"id":"c","sketch":"s","construction":true,
                 "geometry":{"kind":"native","native_kind":"Helix"}}],
            "spatial_sketch_constraints":[
                {"id":"k1","sketch":"s","definition":{"kind":"line_length","entity":"a","parameter":"p"}},
                {"id":"k2","sketch":"s","definition":{"kind":"coincident","first":"a","second":"b"},"active":false},
                {"id":"k3","sketch":"s","definition":{"kind":"parallel_to_direction","entity":"a",
                    "direction":at(0.0,0.0,1.0)}},
                {"id":"k4","sketch":"s","definition":{"kind":"something_new","first":"a"}}]})
    }

    #[test]
    fn every_constraint_is_listed_and_one_we_cannot_describe_is_unread() {
        let design = json!({"spatial_sketch_entities":[
            {"id":"a","construction":true},{"id":"b","construction":false},{"id":"c"}],
            "parameters":[{"id":"p"}]});
        let values = BTreeMap::from([("p", 20.0)]);
        let steps = [json!({"id":"f","operation":{"kind":"sketch_3d","sketch":"s"}})];
        let out = sketch_rows(&steps, &design, &values, &projected());
        assert_eq!(out.len(), 1);
        assert_eq!(
            (out[0]["id"].clone(), out[0]["step"].clone()),
            (json!("s"), json!("f"))
        );
        assert_eq!(out[0]["name"], "Path");
        let curves = out[0]["curves"].as_array().unwrap();
        // The file's own word about a role stays, and silence stays null.
        let roles: Vec<_> = curves.iter().map(|c| c["construction"].clone()).collect();
        assert_eq!(roles, [json!(true), json!(false), Value::Null]);
        assert_eq!(curves[1]["roles"], json!([{"curve":"a","as":"end"}]));
        assert_eq!(curves[2]["kind"], "unread");
        let constraints = out[0]["constraints"].as_array().unwrap();
        assert_eq!(constraints.len(), 4);
        assert_eq!(constraints[0]["kind"], "length");
        assert_eq!(constraints[0]["value"]["value"], 20.0);
        assert_eq!(constraints[0]["value"]["parameter"], "p");
        assert_eq!(constraints[0]["drives"], true);
        assert_eq!(constraints[1]["on"], json!([{"curve":"a"},{"curve":"b"}]));
        assert_eq!(constraints[1]["active"], false);
        assert_eq!(constraints[2]["direction"], json!([0.0, 0.0, 1.0]));
        assert_eq!(constraints[3]["kind"], "unread");
        assert_eq!(constraints[3]["source_kind"], "something_new");
    }

    #[test]
    fn a_3d_sketch_is_its_own_kind_of_step_and_no_flat_use_takes_it() {
        let design = json!({"spatial_sketches":[{"id":"s3"}]});
        with_source(&design, |source| {
            assert_eq!(
                step(source, &json!({"sketch":"s3"})).unwrap(),
                json!({"kind":"sketch_3d","sketch":"s3"})
            );
            assert!(step(source, &json!({"sketch":"flat"})).is_err());
            assert!(refuse(source, Some("s3"), "a path").is_err());
            assert!(refuse(source, Some("flat"), "a path").is_ok());
            assert!(refuse(source, None, "a path").is_ok());
            // A profile on it stays unread, whichever way the profile names it.
            for profile in [
                json!({"kind":"sketch","value":"s3"}),
                json!({"kind":"sketch_entities","value":{"sketch":"s3","entities":["a"]}}),
                json!({"kind":"planar","value":{"kind":"sketch_profiles","value":
                    {"sketch":"s3","profiles":[0]}}}),
            ] {
                let why = super::super::steps::profile(source, "step", &profile).unwrap_err();
                assert!(why.contains("3D sketch"), "{why}");
            }
            // So does a splitting tool.
            let raw = json!({"kind":"split","value":{"mode":{}}});
            let row = json!({"tool":{"kind":"sketch","value":"s3"}});
            let why = super::super::bodies::split_body(source, "step", &row, &raw).unwrap_err();
            assert!(why.contains("3D sketch"), "{why}");
        });
    }

    #[test]
    fn a_row_left_out_says_why_and_an_include_is_marked_from_the_design() {
        let design = json!({"spatial_sketch_entities":[
            {"id":"a","definition":{"kind":"defined","value":{
                "form":{"kind":"derived","value":{"mode":{"kind":"include"}}}}}},
            {"id":"b"}]});
        let projected = json!({"spatial_sketches":[{"id":"s"}],
            "spatial_sketch_entities":[
                {"id":"a","sketch":"s",
                 "geometry":{"kind":"line","start":at(0.0,0.0,0.0),"end":at(1.0,0.0,0.0)}},
                {"id":"b","sketch":"s",
                 "geometry":{"kind":"not_carried","why":"ellipses are not supported yet"}}],
            "spatial_sketch_constraints":[
                {"id":"k","sketch":"s","definition":{"kind":"coincident"}}]});
        let out = sketch_rows(&[], &design, &BTreeMap::new(), &projected);
        assert_eq!(out[0]["curves"][0]["derived"], "include");
        assert!(out[0]["curves"][1].get("derived").is_none());
        assert_eq!(out[0]["curves"][1]["kind"], "unread");
        assert_eq!(
            out[0]["curves"][1]["reason"],
            "ellipses are not supported yet"
        );
        assert_eq!(out[0]["constraints"][0]["kind"], "unread");
        assert_eq!(out[0]["constraints"][0]["source_kind"], "coincident");
    }
}
