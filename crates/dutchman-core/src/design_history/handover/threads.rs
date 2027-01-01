//! Threads: what the design states about the thread of a hole, and threads on faces of their own.
//!
//! Both are read from the design. Its projected row leaves out the start and the diameters, and
//! refuses a whole step for one size that is bound to a parameter.

use serde_json::{json, Map, Value};

use super::super::json::{kind, literal, payload, rows, text};
use super::super::ops;
use super::{faces, loft, picks, Source};

/// The fields of a thread that this module reads.
const KNOWN: &[&str] = &[
    "standard",
    "major_diameter",
    "minor_diameter",
    "pitch_diameter",
    "pitch",
    "hand",
    "length",
    "modeled",
];

/// A thread on a face that no hole step threads.
pub(super) fn step(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    faces::admitted(source, id)?;
    let value = payload(raw);
    ops::refuse_stated(
        value,
        &["face", "start", "spec", "native_options", "source_settings"],
        &[],
    )?;
    let spec = value.get("spec").ok_or("its thread is not stated")?;
    ops::refuse_stated(spec, KNOWN, &[])?;
    let threaded = faces::picked(source, id, value.get("face"), "the faces it threads")?;
    let start = match value.get("start").filter(|start| !start.is_null()) {
        None => json!({"kind": "not_stated"}),
        Some(start) => json!({"kind": "picks", "picks": started(source, id, start)}),
    };
    let described = described(source, id, spec, None, internal(&threaded), &start);
    let mut out = json!({"kind": "thread", "faces": threaded, "thread_spec": described});
    if let (Some(names), Some(fields)) = (loft::source_options(value), out.as_object_mut()) {
        fields.insert("source_options".into(), json!(names));
    }
    Ok(out)
}

/// The thread of a hole. `hole` is the design's hole, whose own standard names the size when the
/// thread names none.
pub(super) fn of_hole(source: &Source<'_>, id: &str, hole: &Value) -> Option<Value> {
    let spec = hole.get("thread").filter(|thread| !thread.is_null())?;
    // A start that is offset from the hole's has no field in the design, which then only marks the
    // feature as incomplete.
    let incomplete = source
        .plan
        .features
        .get(id)
        .is_some_and(|feature| feature.get("unstated").is_some_and(ops::stated));
    let start = json!({"kind": if incomplete { "not_stated" } else { "hole_start" }});
    Some(described(
        source,
        id,
        spec,
        hole.get("standard"),
        Some(true),
        &start,
    ))
}

/// Whether the thread is cut into a hole, when every face says the same.
fn internal(threaded: &[Value]) -> Option<bool> {
    let mut sides = threaded.iter().map(|face| {
        match face
            .pointer("/face/surface/material")
            .and_then(Value::as_str)
        {
            Some("outside") => Some(true),
            Some("inside") => Some(false),
            _ => None,
        }
    });
    let first = sides.next().flatten()?;
    sides.all(|side| side == Some(first)).then_some(first)
}

/// The edges or faces a thread starts from.
fn started(source: &Source<'_>, id: &str, selection: &Value) -> Vec<Value> {
    let edges = rows(selection.get("picks").unwrap_or(&Value::Null), "value").any(|pick| {
        pick.pointer("/resolved/0/kind").and_then(Value::as_str) == Some("edge")
            || pick.pointer("/target/kind").and_then(Value::as_str) == Some("edge")
            || pick
                .pointer("/witness/curves")
                .and_then(Value::as_array)
                .is_some_and(|curves| !curves.is_empty())
    });
    if edges {
        return picks::blend_edges(source, id, selection).0;
    }
    faces::picked(source, id, Some(selection), "the faces it starts from")
        .unwrap_or_else(|reason| vec![json!({"of": "face", "known": "no", "reason": reason})])
}

/// A text or a flag of the design, also when a parameter holds it, and whether the design takes
/// the opposite of it.
fn held<'a>(source: &Source<'a>, stated: &'a Value) -> Result<(&'a Value, bool), String> {
    if let Some(value) = literal(stated) {
        return Ok((value, false));
    }
    let opposite = match kind(stated) {
        Some("parameter") => false,
        Some("negated") => true,
        _ => return Err("it is stated in a form we don't know".to_owned()),
    };
    let id = payload(stated)
        .as_str()
        .ok_or("the parameter it uses has no name")?;
    let row = super::super::parameters::find(source.design, id).map_err(|why| {
        if why.ends_with("is missing") {
            format!("the parameter {id} it uses is not in the file")
        } else {
            format!("more than one parameter in the file can be the {id} it uses")
        }
    })?;
    let value = row
        .get("value")
        .filter(|value| !value.is_null())
        .ok_or_else(|| {
            let name = text(row, "name").unwrap_or(id);
            format!("the parameter {name} has no resolved value")
        })?;
    Ok((payload(value), opposite))
}

/// The size a thread is named by.
fn designation<'a>(source: &Source<'a>, stated: &'a Value) -> Result<&'a str, String> {
    let (value, opposite) = held(source, stated)?;
    value
        .as_str()
        .filter(|_| !opposite)
        .ok_or_else(|| "the parameter it uses does not hold a text".to_owned())
}

/// Whether a thread has its real grooves.
fn modeled(source: &Source<'_>, stated: &Value) -> Result<bool, String> {
    let (value, opposite) = held(source, stated)?;
    value
        .as_bool()
        .map(|value| value != opposite)
        .ok_or_else(|| "the parameter it uses does not hold yes or no".to_owned())
}

/// Everything the design states about a thread. `null` is not stated. What is stated and can't be
/// read is named in `not_read`, with the reason beside it.
fn described(
    source: &Source<'_>,
    id: &str,
    spec: &Value,
    size_of: Option<&Value>,
    internal: Option<bool>,
    start: &Value,
) -> Value {
    let given = |of: &Value, key: &str| of.get(key).is_some_and(|v| !v.is_null());
    let standard = spec
        .get("standard")
        .filter(|v| !v.is_null())
        .or(size_of)
        .unwrap_or(&Value::Null);
    let mut out = Map::new();
    let mut not_read: Vec<(&str, String)> = Vec::new();
    for (name, key) in [
        ("standard", "standard"),
        ("fastener", "kind"),
        ("class", "class"),
    ] {
        out.insert(name.into(), json!(text(standard, key)));
    }
    // What is stated and read, or `null` with the reason kept.
    let mut read = |key: &'static str, stated: Option<Result<Value, String>>| match stated {
        None => Value::Null,
        Some(Ok(value)) => value,
        Some(Err(reason)) => {
            not_read.push((key, reason));
            Value::Null
        }
    };
    let size = standard.get("size").filter(|size| !size.is_null());
    let size = size.map(|size| designation(source, size).map(Value::from));
    out.insert("designation".into(), read("designation", size));
    for key in [
        "major_diameter",
        "minor_diameter",
        "pitch_diameter",
        "pitch",
    ] {
        let size = given(spec, key).then(|| source.stated(spec.get(key), "mm"));
        out.insert(key.into(), read(key, size));
    }
    let hand = given(spec, "hand").then(|| {
        text(spec, "hand")
            .filter(|hand| matches!(*hand, "right" | "left"))
            .map(Value::from)
            .ok_or_else(|| "it is neither right nor left".to_owned())
    });
    out.insert("hand".into(), read("hand", hand));
    let grooves = spec.get("modeled").filter(|modeled| !modeled.is_null());
    let grooves = grooves.map(|stated| modeled(source, stated).map(Value::from));
    out.insert("modeled".into(), read("modeled", grooves));
    out.insert("internal".into(), json!(internal));
    let length = match spec.get("length").filter(|v| !v.is_null()) {
        None => json!({"kind": "not_stated"}),
        Some(stated) => length(source, id, stated).unwrap_or_else(|reason| {
            not_read.push(("length", reason));
            // The source's own words for a length that has no meaning we know.
            match payload(stated)
                .as_str()
                .filter(|_| kind(stated) == Some("native"))
            {
                Some(words) => json!({"kind": "not_described", "source_text": words}),
                None => json!({"kind": "not_described"}),
            }
        }),
    };
    out.insert("length".into(), length);
    out.insert("starts_at".into(), start.clone());
    if !not_read.is_empty() {
        let names: Vec<&str> = not_read.iter().map(|(key, _)| *key).collect();
        out.insert("not_read".into(), json!(names));
        let reasons: Map<String, Value> = not_read
            .into_iter()
            .map(|(key, reason)| (key.to_owned(), json!(reason)))
            .collect();
        out.insert("not_read_reasons".into(), Value::Object(reasons));
    }
    Value::Object(out)
}

/// How far a thread runs, or why that can't be described.
fn length(source: &Source<'_>, id: &str, stated: &Value) -> Result<Value, String> {
    let value = payload(stated);
    Ok(match kind(stated) {
        Some("full") => json!({"kind": "full"}),
        Some("blind") => {
            json!({"kind": "distance", "distance": source.stated(Some(value), "mm")?})
        }
        Some("standard") => json!({"kind": "standard_rule"}),
        Some("to_element") => {
            let offset = match value.get("offset").filter(|v| !v.is_null()) {
                None => Value::Null,
                Some(offset) => source.stated(Some(offset), "mm")?,
            };
            json!({"kind": "to_faces", "offset": offset,
                "faces": faces::picked(source, id, value.get("element"), "the faces it runs to")?})
        }
        Some("native") => {
            return Err("the source states it in a way whose meaning we don't know".to_owned())
        }
        _ => return Err("it is stated in a form we don't know".to_owned()),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::Plan;
    use super::*;
    use std::collections::BTreeMap;

    const STEP: &str = "step";

    fn lit(value: Value) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn at(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn pick(of: &str, id: &str) -> Value {
        json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
            {"target": {"kind": of, "value": id}, "resolved": [{"kind": of, "value": id}]}]}})
    }

    /// A step after a stored shape with a shaft `shaft`, a bore `bore`, and an edge `rim`.
    fn plan(operation: &Value) -> Plan<'static> {
        let mut plan = super::super::bare_plan();
        plan.features.insert(
            STEP.to_owned(),
            Box::leak(Box::new(
                json!({"id": STEP, "definition": {"operation": operation}}),
            )),
        );
        let round = |radius: f64| {
            json!({"kind": "cylinder", "origin": at(0.0, 0.0, 0.0),
                "axis": at(0.0, 0.0, 1.0), "radius": radius})
        };
        plan.input_topologies.push(
            json!({"id": "state", "input_of": STEP, "bodies": ["b"], "faces": ["shaft", "bore"],
                "edges": ["rim"], "edge_geometry": [{"edge": "rim", "curve_kind": "line",
                    "start": at(0.0, 0.0, 0.0), "end": at(1.0, 0.0, 0.0),
                    "tangent": at(1.0, 0.0, 0.0), "interior": at(0.5, 0.0, 0.0), "faces": []}],
                "face_owners": [{"face": "shaft", "body": "b"}, {"face": "bore", "body": "b"}],
                "face_geometry": [{"face": "shaft", "surface": round(5.0), "reversed": false},
                    {"face": "bore", "surface": round(2.0), "reversed": true}]}),
        );
        plan
    }

    fn with_source<T>(plan: &Plan, run: impl FnOnce(&Source<'_>) -> T) -> T {
        let design = json!({"parameters": [{"id": "size", "name": "Size",
            "value": {"kind": "text", "value": "M8x1"}},
            {"id": "smooth", "name": "Smooth", "value": {"kind": "boolean", "value": true}},
            {"id": "empty", "name": "Empty"}]});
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

    fn thread(face: &str, spec: Value) -> Value {
        json!({"kind": "thread", "value": {"face": pick("face", face), "spec": spec,
            "native_options": {}, "source_settings": {}}})
    }

    fn run(raw: &Value) -> Result<Value, String> {
        with_source(&plan(raw), |source| step(source, STEP, raw))
    }

    #[test]
    fn a_thread_on_a_shaft_states_its_size_length_and_start() {
        let mut raw = thread(
            "shaft",
            json!({"standard": {"standard": "ISO Metric", "size": lit(json!("M10x1.5")),
                    "class": "6g"},
                "major_diameter": lit(json!(10.0)), "minor_diameter": lit(json!(8.4)),
                "pitch": lit(json!(1.5)), "hand": "left", "modeled": lit(json!(false)),
                "length": {"kind": "blind", "value": lit(json!(12.0))}}),
        );
        raw["value"]["start"] = pick("edge", "rim");
        raw["value"]["source_settings"] = json!({"test:color": 1});
        let out = run(&raw).unwrap();
        assert_eq!(out["kind"], "thread");
        assert_eq!(out["faces"][0]["id"], "shaft");
        let spec = &out["thread_spec"];
        assert_eq!(spec["standard"], "ISO Metric");
        assert_eq!(spec["designation"], "M10x1.5");
        assert_eq!(spec["class"], "6g");
        assert_eq!(spec["fastener"], Value::Null);
        assert_eq!(spec["major_diameter"], json!({"value": 10.0, "unit": "mm"}));
        assert_eq!(spec["pitch_diameter"], Value::Null);
        assert_eq!(spec["hand"], "left");
        assert_eq!(spec["modeled"], false);
        assert_eq!(spec["internal"], false);
        assert_eq!(spec["length"]["distance"]["value"], 12.0);
        assert_eq!(spec["starts_at"]["picks"][0]["id"], "rim");
        assert!(spec.get("not_read").is_none());
        assert_eq!(out["source_options"], json!(["test:color"]));
    }

    #[test]
    fn a_thread_that_states_nothing_says_so() {
        let out = run(&thread("bore", json!({}))).unwrap();
        let spec = &out["thread_spec"];
        for key in [
            "standard",
            "designation",
            "class",
            "pitch",
            "hand",
            "modeled",
        ] {
            assert_eq!(spec[key], Value::Null, "{key}");
        }
        assert_eq!(spec["internal"], true);
        assert_eq!(spec["length"], json!({"kind": "not_stated"}));
        assert_eq!(spec["starts_at"], json!({"kind": "not_stated"}));
        assert!(spec.get("not_read").is_none());
    }

    #[test]
    fn what_a_thread_states_and_we_cannot_read_is_named() {
        let bound = |id: &str| json!({"kind": "parameter", "value": id});
        let out = run(&thread(
            "bore",
            json!({"standard": {"standard": "ISO", "size": bound("size")},
                "pitch": bound("gone"), "length": {"kind": "native", "value": "x"}}),
        ))
        .unwrap();
        let spec = &out["thread_spec"];
        assert_eq!(spec["designation"], "M8x1");
        assert_eq!(spec["pitch"], Value::Null);
        assert_eq!(
            spec["length"],
            json!({"kind": "not_described", "source_text": "x"})
        );
        assert_eq!(spec["not_read"], json!(["pitch", "length"]));
        let reasons = spec["not_read_reasons"].as_object().unwrap();
        assert_eq!(reasons.len(), 2);
        assert!(!reasons["pitch"].as_str().unwrap().is_empty());
        assert_eq!(
            reasons["length"],
            "the source states it in a way whose meaning we don't know"
        );
    }

    #[test]
    fn a_flag_that_takes_the_opposite_of_its_parameter_is_turned_around() {
        for (form, wanted) in [("parameter", true), ("negated", false)] {
            let out = run(&thread(
                "bore",
                json!({"modeled": {"kind": form, "value": "smooth"}}),
            ))
            .unwrap();
            assert_eq!(out["thread_spec"]["modeled"], wanted, "{form}");
            assert!(out["thread_spec"].get("not_read").is_none());
        }
    }

    #[test]
    fn each_field_that_cannot_be_read_says_why() {
        let bound = |id: &str| json!({"kind": "parameter", "value": id});
        for (spec, field, why) in [
            (
                json!({"standard": {"standard": "ISO", "size": bound("gone")}}),
                "designation",
                "the parameter gone it uses is not in the file",
            ),
            (
                json!({"standard": {"standard": "ISO", "size": bound("empty")}}),
                "designation",
                "the parameter Empty has no resolved value",
            ),
            (
                json!({"standard": {"standard": "ISO", "size": bound("smooth")}}),
                "designation",
                "the parameter it uses does not hold a text",
            ),
            (
                json!({"modeled": bound("size")}),
                "modeled",
                "the parameter it uses does not hold yes or no",
            ),
            (
                json!({"modeled": {"kind": "other"}}),
                "modeled",
                "it is stated in a form we don't know",
            ),
            (
                json!({"modeled": {"kind": "parameter"}}),
                "modeled",
                "the parameter it uses has no name",
            ),
            (
                json!({"hand": "both"}),
                "hand",
                "it is neither right nor left",
            ),
            (
                json!({"length": {"kind": "other"}}),
                "length",
                "it is stated in a form we don't know",
            ),
            (
                json!({"length": {"kind": "to_element", "value": {}}}),
                "length",
                "the faces it runs to are not stated",
            ),
        ] {
            let out = run(&thread("bore", spec)).unwrap();
            let spec = &out["thread_spec"];
            assert_eq!(spec["not_read"], json!([field]));
            assert_eq!(spec["not_read_reasons"], json!({ field: why }));
        }
    }

    #[test]
    fn a_thread_can_run_to_a_face_by_the_standard_or_all_along() {
        for (length, kind) in [
            (json!({"kind": "full"}), "full"),
            (json!({"kind": "standard"}), "standard_rule"),
            (
                json!({"kind": "to_element", "value": {"element": pick("face", "shaft")}}),
                "to_faces",
            ),
        ] {
            let out = run(&thread("bore", json!({"length": length}))).unwrap();
            assert_eq!(out["thread_spec"]["length"]["kind"], kind);
        }
    }

    #[test]
    fn a_thread_on_an_unknown_face_or_with_an_unknown_field_is_refused() {
        assert!(run(&thread("gone", json!({})))
            .unwrap_err()
            .contains("threads"));
        let why = run(&thread("bore", json!({"starts": 2}))).unwrap_err();
        assert!(why.contains("starts"), "{why}");
        let raw = json!({"kind": "thread", "value": {"face": pick("face", "bore")}});
        assert!(run(&raw).unwrap_err().contains("not stated"));
    }

    #[test]
    fn the_thread_of_a_hole_is_internal_and_takes_the_size_of_the_hole() {
        let hole = json!({"standard": {"standard": "ISO", "size": lit(json!("M6"))},
            "thread": {"hand": "right", "length": {"kind": "full"}}});
        let raw = json!({"kind": "hole", "value": hole});
        let spec = with_source(&plan(&raw), |source| of_hole(source, STEP, &hole)).unwrap();
        assert_eq!(spec["designation"], "M6");
        assert_eq!(spec["internal"], true);
        assert_eq!(spec["hand"], "right");
        assert_eq!(spec["starts_at"], json!({"kind": "hole_start"}));
        let plain = json!({});
        assert!(with_source(&plan(&raw), |source| of_hole(source, STEP, &plain)).is_none());
        // The source states something about the hole that the design can't hold.
        let mut incomplete = plan(&raw);
        incomplete.features.insert(
            STEP.to_owned(),
            Box::leak(Box::new(
                json!({"id": STEP, "unstated": "members", "definition": {"operation": raw}}),
            )),
        );
        let spec = with_source(&incomplete, |source| of_hole(source, STEP, &hole)).unwrap();
        assert_eq!(spec["starts_at"], json!({"kind": "not_stated"}));
    }
}
