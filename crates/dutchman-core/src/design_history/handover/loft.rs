//! Lofts and sweeps: their sections, their paths, and how a sweep turns and scales its section.

use serde_json::{json, Map, Value};

use super::super::json::{kind, literal, payload, rows, text, vector};
use super::geometry::number;
use super::{chain, picks, spatial, steps, Source};

/// The names of the source's own options and settings that the row keeps but does not describe.
pub(super) fn source_options(raw: &Value) -> Option<Vec<&str>> {
    let names: Vec<&str> = ["native_options", "source_settings"]
        .into_iter()
        .filter_map(|arena| raw.get(arena)?.as_object())
        .flat_map(|options| options.keys().map(String::as_str))
        .collect();
    (!names.is_empty()).then_some(names)
}

/// Whether the design states a solid (`true`) or a surface (`false`) result.
pub(super) fn solid_form(raw: &Value) -> Option<bool> {
    match raw.pointer("/output/body/kind").and_then(Value::as_str) {
        Some("solid") => Some(true),
        Some("sheet") => Some(false),
        _ => None,
    }
}

/// A switch the row states, `null` when it does not.
fn switch(row: &Value, key: &str) -> Result<Value, String> {
    match row.get(key) {
        None => Ok(Value::Null),
        Some(Value::Bool(on)) => Ok(json!(on)),
        Some(_) => Err(format!("its {key} setting is not a plain yes or no")),
    }
}

/// A number the row states, `None` when it does not.
fn figure(row: &Value, key: &str) -> Result<Option<f64>, String> {
    match row.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| format!("its {key} is not a number")),
    }
}

pub(super) fn loft(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let raw = payload(raw);
    stated_body(row)?;
    if row.get("wall").is_some() {
        return Err(
            "it lofts a thin wall, which dutchman.history/1 has no description for yet".to_owned(),
        );
    }
    let sections = rows(row, "sections")
        .map(|section| loft_section(source, id, section))
        .collect::<Result<Vec<_>, _>>()?;
    if sections.is_empty() {
        return Err("its sections are not stated".to_owned());
    }
    let mut out = Map::new();
    out.insert("kind".into(), json!("loft"));
    out.insert("sections".into(), json!(sections));
    out.insert("closed".into(), switch(row, "closed")?);
    out.insert("ruled".into(), switch(row, "ruled")?);
    out.insert(
        "max_degree".into(),
        match row.get("max_degree") {
            None => Value::Null,
            Some(degree) => json!(degree.as_u64().ok_or("its degree is not a whole number")?),
        },
    );
    let guides = row
        .get("guidance")
        .into_iter()
        .flat_map(|guidance| rows(guidance, "value"))
        .map(|rail| Ok(json!({"path": path(source, id, rail)?.0})))
        .collect::<Result<Vec<_>, String>>()?;
    out.insert("guides".into(), json!(guides));
    // The projection refuses a seam or a stated correspondence, so none is stated here, and the
    // design's own rule is that an absent setting is one the source does not state.
    out.insert("start_alignment".into(), json!("not_stated"));
    out.insert(
        "merge_tangent_faces".into(),
        match raw.pointer("/shape/merge_tangent_faces") {
            None => Value::Null,
            Some(stated) => literal(stated)
                .and_then(Value::as_bool)
                .map(Value::Bool)
                .ok_or("its setting for merging tangent faces is not a plain yes or no")?,
        },
    );
    out.insert(
        "solid".into(),
        json!(row
            .get("solid")
            .and_then(Value::as_bool)
            .ok_or("whether it makes a solid or a surface is not stated")?),
    );
    if let Some(names) = source_options(raw) {
        out.insert("source_options".into(), json!(names));
    }
    out.insert(
        "effect".into(),
        steps::effect(
            source,
            id,
            row.get("op"),
            raw.pointer("/output/boolean/targets"),
        ),
    );
    Ok(Value::Object(out))
}

fn loft_section(source: &Source<'_>, id: &str, section: &Value) -> Result<Value, String> {
    let value = payload(section);
    match kind(section) {
        Some("point") => {
            let at = (kind(value) == Some("point"))
                .then(|| payload(value))
                .and_then(vector)
                .filter(|at| at.iter().all(|n| n.is_finite()))
                .ok_or("a point section has no position in the file")?;
            Ok(json!({"kind": "point", "at": at}))
        }
        Some("profile") => match kind(value) {
            Some("historical_faces") => {
                let faces = json!({"kind": "historical", "value": payload(value)});
                Ok(json!({"kind": "face", "faces": picks::of_row(source, id, &faces, "face")}))
            }
            Some("native") => Err("a section is named only by the source's own selection, \
                which dutchman.history/1 has no description for yet"
                .to_owned()),
            _ => Ok(json!({"kind": "profile", "profile": steps::profile(source, id, value)?})),
        },
        _ => Err("a section is of a kind that is not known".to_owned()),
    }
}

/// A path or a guide, as the curves it runs along in path order. The flag says whether the way
/// it runs is stated, and the row says so as `path_direction`.
///
/// The design states a path as picks "in path order" (cadmpeg `PathRef`), so a path of several
/// picks runs from the first toward the next. Nothing in the design states the direction of a
/// single curve, so a path of one curve has none. A whole sketch has no order of curves either:
/// [`chain::whole`] finds it from their ends, and which way it runs stays open.
fn path(source: &Source<'_>, id: &str, row: &Value) -> Result<(Value, bool), String> {
    let value = payload(row);
    let direction = |count: usize| {
        if count > 1 {
            ("as_listed", true)
        } else {
            ("not_stated", false)
        }
    };
    let along = |sketch: &str, curves: Vec<&str>| {
        if curves.is_empty() || !source.sketches.contains_key(sketch) {
            return Err("its path names curves of a sketch that is not handed over".to_owned());
        }
        if curves.iter().any(|curve| {
            source
                .curves
                .get(curve)
                .is_none_or(|row| text(row, "sketch") != Some(sketch))
        }) {
            return Err("its path names a curve its sketch does not hold".to_owned());
        }
        let (named, directed) = direction(curves.len());
        Ok((
            json!({"kind": "curves", "sketch": sketch, "curves": curves, "path_direction": named}),
            directed,
        ))
    };
    match kind(row) {
        Some("sketch_curves") => {
            let sketch = text(value, "sketch").ok_or("its path names no sketch")?;
            along(
                sketch,
                rows(value, "curves").filter_map(Value::as_str).collect(),
            )
        }
        Some("sketch") => {
            let sketch = value.as_str().ok_or("its path names no sketch")?;
            Ok((whole_sketch(source, sketch)?, false))
        }
        Some("spatial_sketch_curves") => {
            let sketch = text(value, "sketch").ok_or("its path names no sketch")?;
            let curves = rows(value, "curves")
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .ok_or("its path names a curve that is not readable")?;
            curves_in_space(source, sketch, &curves)?;
            let (named, directed) = direction(curves.len());
            Ok((
                json!({"kind": "curves_3d", "sketch": sketch, "curves": curves,
                    "path_direction": named}),
                directed,
            ))
        }
        Some("historical_edges") => {
            let edges = json!({"kind": "historical", "value": value});
            let (named, directed) = direction(rows(value, "edges").count());
            Ok((
                json!({"kind": "edges", "edges": picks::of_row(source, id, &edges, "edge"),
                    "path_direction": named}),
                directed,
            ))
        }
        Some("sketch_chain") => {
            let curves = curves_of_sketches(source, value)?;
            let (named, directed) = direction(curves.len());
            Ok((
                json!({"kind": "curves_of_sketches", "curves": curves, "path_direction": named}),
                directed,
            ))
        }
        // Edges that an earlier step made as curves, known by their own shape in the model.
        Some("wire_edges") => {
            let shapes: Vec<Value> = rows(value, "edges").map(spatial::curve).collect();
            if shapes.is_empty()
                || shapes
                    .iter()
                    .any(|shape| !matches!(text(shape, "kind"), Some("line" | "arc" | "circle")))
            {
                return Err("its path runs along an edge whose shape is not known".to_owned());
            }
            let (named, directed) = direction(shapes.len());
            Ok((
                json!({"kind": "shapes", "shapes": shapes, "path_direction": named}),
                directed,
            ))
        }
        _ => Err("its path is not known".to_owned()),
    }
}

/// The curves of a path that runs through several flat sketches, each with its sketch.
fn curves_of_sketches(source: &Source<'_>, value: &Value) -> Result<Vec<Value>, String> {
    value
        .as_array()
        .filter(|picks| !picks.is_empty())
        .ok_or("the curves of its path are not stated")?
        .iter()
        .map(|pick| {
            let (sketch, curve) = text(pick, "sketch")
                .zip(text(pick, "curve"))
                .ok_or("its path names a curve that is not readable")?;
            if !source.sketches.contains_key(sketch) {
                return Err("its path names curves of a sketch that is not handed over".to_owned());
            }
            if source
                .curves
                .get(curve)
                .is_none_or(|row| text(row, "sketch") != Some(sketch))
            {
                return Err("its path names a curve its sketch does not hold".to_owned());
            }
            Ok(json!({"sketch": sketch, "curve": curve}))
        })
        .collect()
}

/// The path along a whole sketch, flat or 3D.
fn whole_sketch(source: &Source<'_>, sketch: &str) -> Result<Value, String> {
    let space = source.space.sketches.contains(sketch);
    if !space && !source.sketches.contains_key(sketch) {
        return Err("its path is a sketch that is not handed over".to_owned());
    }
    let chain = chain::whole(source, sketch, space)?;
    let mut out = Map::new();
    out.insert(
        "kind".into(),
        json!(if space { "curves_3d" } else { "curves" }),
    );
    out.insert("sketch".into(), json!(sketch));
    out.insert("curves".into(), json!(chain.curves));
    out.insert("path_direction".into(), json!("not_stated"));
    if chain.curves.len() > 1 {
        out.insert("order".into(), json!("from_ends"));
    }
    if chain.closed {
        out.insert("path_start".into(), json!("not_stated"));
    }
    Ok(Value::Object(out))
}

/// Checks that a path can name these curves of a 3D sketch: we hand over each one with its shape.
fn curves_in_space(source: &Source<'_>, sketch: &str, curves: &[&str]) -> Result<(), String> {
    if curves.is_empty() || !source.space.sketches.contains(sketch) {
        return Err("its path names curves of a 3D sketch that is not handed over".to_owned());
    }
    for curve in curves {
        let row = source
            .space
            .curves
            .get(curve)
            .filter(|row| text(row, "sketch") == Some(sketch))
            .ok_or("its path names a curve its 3D sketch does not hold")?;
        let shape = spatial::curve(row.get("geometry").unwrap_or(&Value::Null));
        match text(&shape, "kind") {
            Some("unread") | None => {
                return Err("its path runs along a curve of a 3D sketch whose shape is not known"
                    .to_owned())
            }
            Some("point") => {
                return Err("its path names a point of a 3D sketch as a curve".to_owned())
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// How much of a path or guide a sweep covers, on either side of its section.
fn extent(row: Option<&Value>) -> Value {
    row.map_or(Value::Null, |extent| {
        json!({"along_fraction": number(extent, "along_fraction"),
            "against_fraction": number(extent, "against_fraction")})
    })
}

fn sweep_section(
    source: &Source<'_>,
    id: &str,
    section: Option<&Value>,
    stated_diameter: Option<&Value>,
) -> Result<Value, String> {
    let section = section.ok_or("its section is not stated")?;
    match kind(section) {
        Some("profile") => {
            let planar = payload(section);
            let inner = if kind(planar) == Some("planar") {
                payload(planar)
            } else {
                planar
            };
            let profile = match kind(inner) {
                Some("sketch_curves") => json!({"kind": "sketch_entities", "value": {
                    "sketch": payload(inner).get("sketch"),
                    "entities": payload(inner).get("curves")}}),
                Some("historical_edges" | "spatial_sketch_curves") => {
                    return Err(
                        "its section is picked as edges of a body or curves of a 3D \
                        sketch, which dutchman.history/1 has no description for yet"
                            .to_owned(),
                    )
                }
                _ => inner.clone(),
            };
            Ok(json!({"kind": "profile", "profile": steps::profile(source, id, &profile)?}))
        }
        // A circle given by its size in place of a sketch. Neither the row nor the source
        // model says where its center lies.
        Some("generated")
            if payload(section).get("kind").and_then(Value::as_str) == Some("circle") =>
        {
            let diameter = number(payload(section), "diameter")
                .ok_or("the diameter of its section is not a number")?;
            Ok(json!({"kind": "circle",
                "diameter": source.dimension(diameter, "mm", stated_diameter),
                "center": "not_stated"}))
        }
        _ => Err("a section the source gives by size has no description in \
            dutchman.history/1 yet"
            .to_owned()),
    }
}

/// A body form the source does not state is taken as a solid only for a writer that proves it.
fn stated_body(row: &Value) -> Result<(), String> {
    if row.get("unstated_body").is_some() {
        return Err("whether it makes a solid or a surface is not stated".to_owned());
    }
    Ok(())
}

pub(super) fn sweep(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let raw = payload(raw);
    stated_body(row)?;
    let shape = row.get("shape").ok_or("its shape is not stated")?;
    let solid = match text(shape, "kind") {
        Some("solid") => true,
        Some("surface") => false,
        _ => return Err("whether it makes a solid or a surface is not stated".to_owned()),
    };
    let (way, directed) = path(source, id, row.get("path").ok_or("it has no path")?)?;
    let twist = figure(row, "twist")?;
    let scale = figure(row, "scale")?;
    // The draft angle has no stated sign: which way it narrows the section is not in the file.
    if figure(row, "taper")?.is_some_and(|taper| taper != 0.0) {
        return Err(
            "it tapers its section, and the file states the angle but not which way \
            it narrows, so dutchman.history/1 has no description for it yet"
                .to_owned(),
        );
    }
    let partial = row.get("path_extent");
    // What turns or scales along the path, or covers part of it, needs the way the path runs. A
    // twist of zero and a scale of one change nothing and need no direction.
    if !directed
        && (partial.is_some()
            || twist.is_some_and(|angle| angle != 0.0)
            || scale.is_some_and(|factor| factor != 1.0))
    {
        return Err(
            "a part of its path, a twist, or an end scale depends on which way the \
            path runs, and that is not stated for this path"
                .to_owned(),
        );
    }
    let mut out = Map::new();
    out.insert("kind".into(), json!("sweep"));
    out.insert(
        "section".into(),
        sweep_section(
            source,
            id,
            shape.get("section"),
            raw.pointer("/section/shape/value/diameter"),
        )?,
    );
    out.insert("path".into(), way);
    out.insert("path_extent".into(), extent(partial));
    out.insert(
        "orientation".into(),
        match row.get("orientation") {
            None => json!({"kind": "not_stated"}),
            Some(orientation) => match kind(orientation) {
                Some("corrected_frenet") => json!({"kind": "minimum_twist"}),
                Some(plain @ ("fixed" | "frenet" | "follow_path")) => json!({"kind": plain}),
                Some("binormal") => {
                    return Err(
                        "it holds one axis of its section along a direction, and the \
                        file does not say which axis"
                            .to_owned(),
                    )
                }
                Some("auxiliary" | "guide_surface") => {
                    return Err("it is oriented by a curve or by faces, which \
                        dutchman.history/1 has no description for yet"
                        .to_owned())
                }
                _ => return Err("how it orients its section is not known".to_owned()),
            },
        },
    );
    // Positive is right-handed about the path's direction: cadmpeg's design model, "Twist and
    // scaling" in section 6.3 of its cadir-v11 document, for `Twist::Angle`, the total twist.
    out.insert(
        "twist".into(),
        twist.map_or(Value::Null, |angle| source.dimension(angle, "rad", None)),
    );
    out.insert("end_scale".into(), json!(scale));
    out.insert(
        "transition".into(),
        match text(row, "transition") {
            None => Value::Null,
            Some("transformed") => json!("carried"),
            Some("right_corner") => json!("mitre"),
            Some("round_corner") => json!("round"),
            Some(_) => return Err("how it passes a corner of its path is not known".to_owned()),
        },
    );
    if let Some(rail) = row.get("guide_rail") {
        let (guide, guide_directed) = path(source, id, rail.get("path").unwrap_or(&Value::Null))?;
        if rail.get("extent").is_some() && !guide_directed {
            return Err(
                "a part of its guide depends on which way the guide runs, and that \
                is not stated for this guide"
                    .to_owned(),
            );
        }
        out.insert(
            "guide".into(),
            json!({"path": guide, "path_extent": extent(rail.get("extent"))}),
        );
    }
    out.insert("solid".into(), json!(solid));
    if let Some(names) = source_options(raw) {
        out.insert("source_options".into(), json!(names));
    }
    out.insert(
        "effect".into(),
        steps::effect(
            source,
            id,
            shape.get("op"),
            raw.pointer("/output/boolean/targets"),
        ),
    );
    Ok(Value::Object(out))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
pub(super) mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// A source with circle sketches `s1` and `s2`, a sketch `s3` of the line `l1`, and a sketch
    /// `s4` of two lines that join at (1, 0). None of the curves is a helper. The parameter `w`
    /// is 2.
    pub(in super::super) fn with_source<R>(run: impl FnOnce(&Source<'_>) -> R) -> R {
        let plan = super::super::bare_plan();
        let sketch = |id: &str, curve: &str| json!({"id": id, "profiles": [[{"entity": curve}]]});
        let circle = |id: &str, sketch: &str, radius: f64| {
            json!({"id": id, "sketch": sketch, "construction": false,
                "geometry": {"kind": "circle", "center": {"u": 0.0, "v": 0.0}, "radius": radius}})
        };
        let line = |id: &str, sketch: &str, start: [f64; 2], end: [f64; 2]| {
            json!({"id": id, "sketch": sketch, "construction": false,
                "geometry": line_shape(start, end)})
        };
        let rings = [
            ("s1", sketch("s1", "c1")),
            ("s2", sketch("s2", "c2")),
            ("s3", json!({"id": "s3"})),
            ("s4", json!({"id": "s4"})),
        ];
        let curves = [
            circle("c1", "s1", 5.0),
            circle("c2", "s2", 3.0),
            line("l1", "s3", [0.0, 0.0], [1.0, 0.0]),
            line("m1", "s4", [0.0, 0.0], [1.0, 0.0]),
            line("m2", "s4", [1.0, 0.0], [1.0, 1.0]),
        ];
        let design = json!({"sketch_entities": curves});
        let values = BTreeMap::from([("w", 2.0)]);
        let unmoved = |_: &str, _: &str| true;
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: rings.iter().map(|(id, row)| (*id, row)).collect(),
            curves: curves
                .iter()
                .filter_map(|row| Some((text(row, "id")?, row)))
                .collect(),
            values: &values,
        };
        run(&source)
    }

    fn line_shape(start: [f64; 2], end: [f64; 2]) -> Value {
        json!({"kind": "line", "start": {"u": start[0], "v": start[1]},
            "end": {"u": end[0], "v": end[1]}})
    }

    fn raw(output: &Value) -> Value {
        json!({"kind": "loft", "value": {"output": output, "native_options": {}}})
    }

    fn solid_new() -> Value {
        json!({"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}})
    }

    fn section(sketch: &str) -> Value {
        json!({"kind": "profile", "value": {"kind": "sketch", "value": sketch}})
    }

    fn row() -> Value {
        json!({"sections": [section("s1"), section("s2")], "solid": true, "op": "new_body"})
    }

    fn run_loft(row: &Value, raw: &Value) -> Result<Value, String> {
        with_source(|source| loft(source, "f1", row, raw))
    }

    #[test]
    fn a_loft_states_its_sections_in_order_and_what_it_does() {
        let mut row = row();
        row["closed"] = json!(false);
        row["ruled"] = json!(true);
        let out = run_loft(&row, &raw(&solid_new())).unwrap();
        assert_eq!(out["kind"], "loft");
        let sections = out["sections"].as_array().unwrap();
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0]["kind"], "profile");
        assert_eq!(sections[0]["profile"]["kind"], "boundaries");
        assert_eq!(sections[0]["profile"]["sketch"], "s1");
        assert_eq!(sections[1]["profile"]["sketch"], "s2");
        assert_eq!(out["closed"], false);
        assert_eq!(out["ruled"], true);
        assert_eq!(out["max_degree"], Value::Null);
        assert_eq!(out["guides"], json!([]));
        assert_eq!(out["start_alignment"], "not_stated");
        assert_eq!(out["merge_tangent_faces"], Value::Null);
        assert_eq!(out["solid"], true);
        assert_eq!(out["effect"], json!({"result": "new_body"}));
        assert!(out.get("source_options").is_none());
    }

    #[test]
    fn what_the_loft_does_not_state_stays_null() {
        let out = run_loft(&row(), &raw(&solid_new())).unwrap();
        assert_eq!(out["closed"], Value::Null);
        assert_eq!(out["ruled"], Value::Null);
    }

    #[test]
    fn merging_tangent_faces_is_handed_over_and_must_be_plain() {
        let mut raw = raw(&solid_new());
        raw["value"]["shape"] = json!({"merge_tangent_faces": {"kind": "literal", "value": true}});
        assert_eq!(run_loft(&row(), &raw).unwrap()["merge_tangent_faces"], true);
        raw["value"]["shape"] = json!({"merge_tangent_faces": {"kind": "parameter", "value": "w"}});
        assert!(run_loft(&row(), &raw)
            .unwrap_err()
            .contains("merging tangent faces"));
    }

    #[test]
    fn a_surface_loft_that_joins_says_so() {
        let mut row = row();
        row["solid"] = json!(false);
        row["op"] = json!("join");
        row["max_degree"] = json!(3);
        let output = json!({"body": {"kind": "sheet"},
            "boolean": {"kind": "apply", "op": {"kind": "join"}}});
        let out = run_loft(&row, &raw(&output)).unwrap();
        assert_eq!(out["solid"], false);
        assert_eq!(out["max_degree"], 3);
        assert_eq!(out["effect"]["result"], "join");
        assert_eq!(out["effect"]["bodies"], json!({"stated": "no"}));
    }

    #[test]
    fn point_ends_come_first_and_last_and_a_point_without_a_position_is_refused() {
        let point = |z: f64| {
            json!({"kind": "point", "value": {"kind": "point",
                "value": {"x": 0.0, "y": 0.0, "z": z}}})
        };
        let mut row = row();
        row["sections"] = json!([point(0.0), section("s1"), point(9.0)]);
        let out = run_loft(&row, &raw(&solid_new())).unwrap();
        assert_eq!(
            out["sections"][0],
            json!({"kind": "point", "at": [0.0, 0.0, 0.0]})
        );
        assert_eq!(
            out["sections"][2],
            json!({"kind": "point", "at": [0.0, 0.0, 9.0]})
        );
        row["sections"][2] = json!({"kind": "point", "value": {"kind": "native_point",
            "value": "unresolved design point"}});
        assert!(run_loft(&row, &raw(&solid_new()))
            .unwrap_err()
            .contains("no position"));
    }

    #[test]
    fn a_face_section_lists_its_faces_and_says_when_the_shape_is_not_stored() {
        let mut row = row();
        row["sections"][0] = json!({"kind": "profile", "value": {"kind": "historical_faces",
            "value": {"state": "gone", "faces": ["f:1"]}}});
        let out = run_loft(&row, &raw(&solid_new())).unwrap();
        assert_eq!(out["sections"][0]["kind"], "face");
        assert_eq!(out["sections"][0]["faces"][0]["of"], "face");
        assert_eq!(out["sections"][0]["faces"][0]["known"], "no");
    }

    #[test]
    fn a_section_named_only_by_the_source_makes_the_step_unread() {
        let mut row = row();
        row["sections"][1] = json!({"kind": "profile",
            "value": {"kind": "native", "value": "design native section"}});
        assert!(run_loft(&row, &raw(&solid_new()))
            .unwrap_err()
            .contains("source's own selection"));
        row["sections"][1] = json!({"kind": "placed"});
        assert!(run_loft(&row, &raw(&solid_new())).is_err());
    }

    #[test]
    fn guides_are_paths_and_a_whole_sketch_is_one_when_its_curves_are_a_chain() {
        let mut row = row();
        row["guidance"] = json!({"kind": "guides", "value": [
            {"kind": "sketch_curves", "value": {"sketch": "s3", "curves": ["l1"]}}]});
        let out = run_loft(&row, &raw(&solid_new())).unwrap();
        assert_eq!(
            out["guides"],
            json!([{"path": {"kind": "curves", "sketch": "s3", "curves": ["l1"],
                "path_direction": "not_stated"}}])
        );
        row["guidance"]["value"] = json!([{"kind": "sketch", "value": "s4"}]);
        let out = run_loft(&row, &raw(&solid_new())).unwrap();
        assert_eq!(
            out["guides"],
            json!([{"path": {"kind": "curves", "sketch": "s4", "curves": ["m1", "m2"],
                "path_direction": "not_stated", "order": "from_ends"}}])
        );
        row["guidance"]["value"] = json!([{"kind": "sketch", "value": "s3"}]);
        let out = run_loft(&row, &raw(&solid_new())).unwrap();
        assert_eq!(out["guides"][0]["path"]["curves"], json!(["l1"]));
        row["guidance"]["value"] =
            json!([{"kind": "sketch_curves", "value": {"sketch": "s3", "curves": ["m1"]}}]);
        assert!(run_loft(&row, &raw(&solid_new())).is_err());
    }

    #[test]
    fn the_names_of_unread_source_options_are_handed_over() {
        let mut raw = raw(&solid_new());
        raw["value"]["native_options"] = json!({"vendor:option": {"kind": "literal", "value": 1}});
        let out = run_loft(&row(), &raw).unwrap();
        assert_eq!(out["source_options"], json!(["vendor:option"]));
    }

    #[test]
    fn a_loft_without_a_stated_form_or_sections_is_refused() {
        let mut row = row();
        row["solid"] = Value::Null;
        assert!(run_loft(&row, &raw(&solid_new())).is_err());
        let empty = json!({"sections": [], "solid": true, "op": "new_body"});
        assert!(run_loft(&empty, &raw(&solid_new())).is_err());
        let mut row = self::row();
        row["closed"] = json!("yes");
        assert!(run_loft(&row, &raw(&solid_new())).is_err());
    }

    fn sweep_row() -> Value {
        json!({"shape": {"kind": "solid", "op": "new_body",
                "section": {"kind": "profile", "value": {"kind": "planar",
                    "value": {"kind": "sketch", "value": "s1"}}}},
            "path": {"kind": "sketch_curves", "value": {"sketch": "s3", "curves": ["l1"]}}})
    }

    fn sweep_raw() -> Value {
        json!({"kind": "sweep", "value": {"output": solid_new(), "native_options": {}}})
    }

    fn run_sweep(row: &Value) -> Result<Value, String> {
        with_source(|source| sweep(source, "f1", row, &sweep_raw()))
    }

    fn chain_row() -> Value {
        let mut row = sweep_row();
        row["path"] =
            json!({"kind": "sketch_curves", "value": {"sketch": "s4", "curves": ["m1", "m2"]}});
        row
    }

    #[test]
    fn a_sweep_states_section_path_turns_scale_and_guide() {
        let mut row = chain_row();
        row["path_extent"] = json!({"along_fraction": 0.75});
        row["orientation"] = json!({"kind": "corrected_frenet"});
        row["twist"] = json!(1.5);
        row["scale"] = json!(2.0);
        row["transition"] = json!("right_corner");
        row["guide_rail"] = json!({"path": {"kind": "sketch_curves",
            "value": {"sketch": "s4", "curves": ["m2", "m1"]}},
            "extent": {"against_fraction": 0.25}});
        let out = run_sweep(&row).unwrap();
        assert_eq!(out["kind"], "sweep");
        assert_eq!(out["section"]["profile"]["kind"], "boundaries");
        assert_eq!(
            out["path"],
            json!({"kind": "curves", "sketch": "s4", "curves": ["m1", "m2"],
                "path_direction": "as_listed"})
        );
        assert_eq!(
            out["path_extent"],
            json!({"along_fraction": 0.75, "against_fraction": null})
        );
        assert_eq!(out["orientation"], json!({"kind": "minimum_twist"}));
        assert_eq!(out["twist"], json!({"value": 1.5, "unit": "rad"}));
        assert_eq!(out["end_scale"], 2.0);
        assert_eq!(out["transition"], "mitre");
        assert_eq!(out["guide"]["path"]["curves"], json!(["m2", "m1"]));
        assert_eq!(
            out["guide"]["path_extent"],
            json!({"along_fraction": null, "against_fraction": 0.25})
        );
        assert_eq!(out["solid"], true);
        assert_eq!(out["effect"], json!({"result": "new_body"}));
    }

    #[test]
    fn a_plain_sweep_leaves_what_it_does_not_state_null() {
        let out = run_sweep(&sweep_row()).unwrap();
        assert_eq!(out["path_extent"], Value::Null);
        assert_eq!(out["orientation"], json!({"kind": "not_stated"}));
        assert_eq!(out["twist"], Value::Null);
        assert_eq!(out["end_scale"], Value::Null);
        assert_eq!(out["transition"], Value::Null);
        assert_eq!(out["path"]["path_direction"], "not_stated");
        assert!(out.get("guide").is_none());
        assert!(out.get("source_options").is_none());
    }

    #[test]
    fn a_surface_sweep_that_cuts_says_so() {
        let mut row = sweep_row();
        row["shape"]["kind"] = json!("surface");
        row["shape"]["op"] = json!("cut");
        let out = run_sweep(&row).unwrap();
        assert_eq!(out["solid"], false);
        assert_eq!(out["effect"]["result"], "cut");
    }

    #[test]
    fn a_section_of_curves_becomes_curves() {
        let mut row = sweep_row();
        row["shape"]["section"]["value"]["value"] =
            json!({"kind": "sketch_curves", "value": {"sketch": "s1", "curves": ["c1"]}});
        let out = run_sweep(&row).unwrap();
        assert_eq!(out["section"]["profile"]["kind"], "curves");
        assert_eq!(out["section"]["profile"]["curves"], json!(["c1"]));
    }

    #[test]
    fn what_depends_on_the_way_a_path_runs_needs_a_path_with_a_stated_way() {
        // A single curve states no direction, and neither does a lone edge.
        let row = sweep_row();
        assert_eq!(
            run_sweep(&row).unwrap()["path"]["path_direction"],
            "not_stated"
        );
        for (key, value) in [
            ("twist", json!(0.5)),
            ("scale", json!(2.0)),
            ("path_extent", json!({"along_fraction": 0.5})),
        ] {
            let mut turned = row.clone();
            turned[key] = value.clone();
            assert!(
                run_sweep(&turned).unwrap_err().contains("which way"),
                "{key}"
            );
            // Several curves run in the order listed.
            let mut chain = chain_row();
            chain[key] = value;
            assert!(run_sweep(&chain).is_ok(), "{key}");
        }
        // No twist and no scaling need no direction.
        let mut plain = row.clone();
        plain["twist"] = json!(0.0);
        plain["scale"] = json!(1.0);
        assert!(run_sweep(&plain).is_ok());
        let mut rail = sweep_row();
        rail["guide_rail"] = json!({"path": {"kind": "sketch_curves",
            "value": {"sketch": "s3", "curves": ["l1"]}}, "extent": {"along_fraction": 0.5}});
        assert!(run_sweep(&rail).unwrap_err().contains("guide"));
        rail["guide_rail"].as_object_mut().unwrap().remove("extent");
        assert!(run_sweep(&rail).is_ok());
    }

    #[test]
    fn the_names_of_a_sweeps_unread_options_are_handed_over() {
        let raw = json!({"kind": "sweep", "value": {"output": solid_new(),
            "native_options": {"dutchman:linearize": {"kind": "literal", "value": false}},
            "source_settings": {"dutchman:transformation": {"kind": "literal", "value": "constant"}}}});
        let out = with_source(|source| sweep(source, "f1", &sweep_row(), &raw)).unwrap();
        assert_eq!(
            out["source_options"],
            json!(["dutchman:linearize", "dutchman:transformation"])
        );
    }

    #[test]
    fn a_sweep_that_states_what_cannot_be_described_is_refused() {
        let refused = |change: &dyn Fn(&mut Value)| {
            let mut row = sweep_row();
            change(&mut row);
            run_sweep(&row).unwrap_err()
        };
        assert!(refused(&|row| row["taper"] = json!(0.1)).contains("tapers"));
        assert!(refused(&|row| row["orientation"] =
            json!({"kind": "binormal", "direction": {"x": 0.0, "y": 0.0, "z": 1.0}}))
        .contains("which axis"));
        assert!(
            refused(&|row| row["orientation"] = json!({"kind": "auxiliary"}))
                .contains("by a curve or by faces")
        );
        assert!(
            refused(&|row| row["shape"]["section"] = json!({"kind": "generated"}))
                .contains("by size")
        );
        assert!(refused(&|row| row["transition"] = json!("open")).contains("corner"));
        assert!(refused(&|row| row["path"] =
            json!({"kind": "spatial_sketch_curves", "value": {"sketch": "x", "curves": ["y"]}}))
        .contains("3D sketch that is not handed over"));
        assert!(refused(&|row| row["shape"]["section"]["value"]["value"] =
            json!({"kind": "historical_edges", "value": {"state": "x", "edges": ["e"]}}))
        .contains("edges"));
    }

    #[test]
    fn a_sweep_with_a_taper_of_zero_has_none() {
        let mut row = sweep_row();
        row["taper"] = json!(0.0);
        assert!(run_sweep(&row).is_ok());
    }

    #[test]
    fn a_sweep_path_of_edges_lists_them_with_how_they_are_known() {
        let mut row = sweep_row();
        row["path"] = json!({"kind": "historical_edges",
            "value": {"state": "gone", "edges": ["e:1", "e:2"]}});
        let out = run_sweep(&row).unwrap();
        assert_eq!(out["path"]["kind"], "edges");
        assert_eq!(out["path"]["edges"][0]["of"], "edge");
        assert_eq!(out["path"]["edges"][0]["known"], "no");
        assert_eq!(out["path"]["path_direction"], "as_listed");
        row["twist"] = json!(1.0);
        assert!(run_sweep(&row).is_ok());
        row["path"]["value"]["edges"] = json!(["e:1"]);
        assert_eq!(
            run_sweep(&row).unwrap_err(),
            "a part of its path, a twist, or an end scale depends on which way the \
            path runs, and that is not stated for this path"
        );
    }

    #[test]
    fn a_thin_loft_and_an_unstated_body_form_are_unread() {
        for (key, value, word) in [
            (
                "wall",
                json!({"thickness": 1.0, "side": "left"}),
                "thin wall",
            ),
            ("unstated_body", json!(true), "solid or a surface"),
        ] {
            let mut lofted = row();
            lofted[key] = value;
            let why = run_loft(&lofted, &raw(&solid_new())).unwrap_err();
            assert!(why.contains(word), "{why}");
        }
        let mut swept = sweep_row();
        swept["unstated_body"] = json!(true);
        assert!(run_sweep(&swept)
            .unwrap_err()
            .contains("solid or a surface"));
    }

    #[test]
    fn a_sweep_of_a_circle_given_by_size_states_its_diameter() {
        let mut swept = sweep_row();
        swept["shape"]["section"] =
            json!({"kind": "generated", "value": {"kind": "circle", "diameter": 4.0}});
        let out = run_sweep(&swept).unwrap();
        assert_eq!(
            out["section"],
            json!({"kind": "circle", "diameter": {"value": 4.0, "unit": "mm"},
                "center": "not_stated"})
        );
    }

    /// A sketch curve: its id, its sketch, whether the file calls it a helper, and its shape.
    type Drawn = (&'static str, &'static str, Option<bool>, Value);

    /// Runs `run` on a source that has only these curves, flat ones and ones of 3D sketches.
    fn with_drawn<R>(flat: &[Drawn], space: &[Drawn], run: impl FnOnce(&Source<'_>) -> R) -> R {
        let plan = super::super::bare_plan();
        let stated = |curves: &[Drawn]| -> Vec<Value> {
            curves
                .iter()
                .map(|(id, sketch, helper, _)| {
                    json!({"id": id, "sketch": sketch, "construction": helper})
                })
                .collect()
        };
        // The projection reads a role the file leaves open as an ordinary curve, and has no row
        // for a curve without a shape.
        let projected = |curves: &[Drawn]| -> Vec<Value> {
            curves
                .iter()
                .filter(|(.., shape)| !shape.is_null())
                .map(|(id, sketch, helper, shape)| {
                    json!({"id": id, "sketch": sketch, "construction": helper.unwrap_or(false),
                        "geometry": shape})
                })
                .collect()
        };
        let design = json!({"sketch_entities": stated(flat),
            "spatial_sketch_entities": stated(space)});
        let (flat_rows, space_rows) = (projected(flat), projected(space));
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| true;
        let empty = json!({});
        let source = Source {
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: flat.iter().map(|(_, sketch, ..)| (*sketch, &empty)).collect(),
            curves: flat_rows
                .iter()
                .filter_map(|row| Some((text(row, "id")?, row)))
                .collect(),
            space: super::super::Space {
                sketches: space.iter().map(|(_, sketch, ..)| *sketch).collect(),
                curves: space_rows
                    .iter()
                    .filter_map(|row| Some((text(row, "id")?, row)))
                    .collect(),
            },
            values: &values,
        };
        run(&source)
    }

    fn whole(sketch: &str) -> Value {
        json!({"kind": "sketch", "value": sketch})
    }

    fn flat_path(curves: &[Drawn], path_row: &Value) -> Result<(Value, bool), String> {
        with_drawn(curves, &[], |source| path(source, "f1", path_row))
    }

    fn space_path(curves: &[Drawn], path_row: &Value) -> Result<(Value, bool), String> {
        with_drawn(&[], curves, |source| path(source, "f1", path_row))
    }

    fn drawn(id: &'static str, helper: Option<bool>, start: [f64; 2], end: [f64; 2]) -> Drawn {
        (id, "s", helper, line_shape(start, end))
    }

    fn space_line(id: &'static str, start: [f64; 3], end: [f64; 3]) -> Drawn {
        let at = |p: [f64; 3]| json!({"x": p[0], "y": p[1], "z": p[2]});
        (
            id,
            "p",
            Some(false),
            json!({"kind": "line", "start": at(start), "end": at(end)}),
        )
    }

    #[test]
    fn a_whole_sketch_is_a_path_in_the_order_its_ends_give() {
        // `c` is drawn against the others, and the sketch lists the middle curve first.
        let chain = [
            drawn("a", Some(false), [5.0, 0.0], [5.0, 5.0]),
            drawn("b", Some(false), [0.0, 0.0], [5.0, 0.0]),
            drawn("c", Some(false), [-4.0, 5.0], [5.0, 5.0]),
        ];
        let (out, directed) = flat_path(&chain, &whole("s")).unwrap();
        assert_eq!(
            out,
            json!({"kind": "curves", "sketch": "s", "curves": ["b", "a", "c"],
                "path_direction": "not_stated", "order": "from_ends"})
        );
        assert!(!directed);
        // Closing it leaves no place to begin.
        let mut ring = chain.to_vec();
        ring.push(drawn("d", Some(false), [-4.0, 5.0], [0.0, 0.0]));
        let (out, directed) = flat_path(&ring, &whole("s")).unwrap();
        assert_eq!(out["curves"], json!(["a", "c", "d", "b"]));
        assert_eq!(out["path_start"], "not_stated");
        assert!(!directed);
    }

    #[test]
    fn helpers_and_points_are_no_part_of_a_whole_sketch_and_an_open_role_refuses_it() {
        let point = |id: &'static str, helper| -> Drawn {
            (id, "s", helper, json!({"kind": "point", "position": {"u": 5.0, "v": 0.0}}))
        };
        let mut curves = vec![
            drawn("a", Some(false), [0.0, 0.0], [5.0, 0.0]),
            drawn("b", Some(true), [5.0, 0.0], [5.0, 5.0]),
            point("c", None),
            point("d", Some(false)),
        ];
        let (out, _) = flat_path(&curves, &whole("s")).unwrap();
        assert_eq!(
            out,
            json!({"kind": "curves", "sketch": "s", "curves": ["a"],
                "path_direction": "not_stated"})
        );
        curves[1].2 = None;
        let why = flat_path(&curves, &whole("s")).unwrap_err();
        assert!(why.contains("helper curve"), "{why}");
    }

    #[test]
    fn a_whole_sketch_with_a_branch_a_gap_or_a_curve_left_out_is_refused() {
        let with = |start, end| {
            [
                drawn("a", Some(false), [0.0, 0.0], [5.0, 0.0]),
                drawn("b", Some(false), [5.0, 0.0], [5.0, 5.0]),
                drawn("c", Some(false), start, end),
            ]
        };
        let why = flat_path(&with([5.0, 0.0], [9.0, 0.0]), &whole("s")).unwrap_err();
        assert!(why.contains("more than two ends"), "{why}");
        let why = flat_path(&with([5.0, 5.1], [9.0, 9.0]), &whole("s")).unwrap_err();
        assert!(why.contains("join end to end"), "{why}");
        // The design has a curve that the projection has no row for.
        let [a, b, mut c] = with([5.0, 5.0], [9.0, 9.0]);
        c.3 = Value::Null;
        let why = flat_path(&[a, b, c], &whole("s")).unwrap_err();
        assert!(why.contains("shape of one"), "{why}");
        assert!(flat_path(&with([5.0, 5.0], [9.0, 9.0]), &whole("other"))
            .unwrap_err()
            .contains("not handed over"));
    }

    #[test]
    fn a_path_in_a_3d_sketch_has_a_kind_of_its_own_and_keeps_the_stated_order() {
        let curves = [
            space_line("a", [5.0, 0.0, 0.0], [5.0, 0.0, 9.0]),
            space_line("b", [0.0, 0.0, 0.0], [5.0, 0.0, 0.0]),
        ];
        let named = |curves: &[&str]| {
            json!({"kind": "spatial_sketch_curves",
                "value": {"sketch": "p", "curves": curves}})
        };
        let (out, directed) = space_path(&curves, &named(&["b", "a"])).unwrap();
        assert_eq!(
            out,
            json!({"kind": "curves_3d", "sketch": "p", "curves": ["b", "a"],
                "path_direction": "as_listed"})
        );
        assert!(directed);
        let (out, directed) = space_path(&curves, &named(&["a"])).unwrap();
        assert_eq!(out["path_direction"], "not_stated");
        assert!(!directed);
        // The whole sketch has the order its ends give, and no direction.
        let (out, directed) = space_path(&curves, &whole("p")).unwrap();
        assert_eq!(
            out,
            json!({"kind": "curves_3d", "sketch": "p", "curves": ["a", "b"],
                "path_direction": "not_stated", "order": "from_ends"})
        );
        assert!(!directed);
        for refused in [named(&["a", "x"]), named(&[])] {
            assert!(space_path(&curves, &refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn one_unread_curve_makes_a_path_in_a_3d_sketch_unread() {
        let curves = [
            space_line("a", [0.0, 0.0, 0.0], [5.0, 0.0, 0.0]),
            (
                "b",
                "p",
                Some(false),
                json!({"kind": "native", "native_kind": "Helix"}),
            ),
            (
                "c",
                "p",
                None,
                json!({"kind": "point", "position": {"x": 0.0, "y": 0.0, "z": 0.0}}),
            ),
        ];
        let named = |curves: [&str; 2]| {
            json!({"kind": "spatial_sketch_curves",
                "value": {"sketch": "p", "curves": curves}})
        };
        for refused in [named(["a", "b"]), whole("p")] {
            let why = space_path(&curves, &refused).unwrap_err();
            assert!(why.contains("not known"), "{why}");
        }
        assert!(space_path(&curves, &named(["a", "c"]))
            .unwrap_err()
            .contains("a point"));
    }

    #[test]
    fn a_whole_sketch_path_takes_no_twist_scale_or_part() {
        let mut row = sweep_row();
        row["path"] = whole("s4");
        assert_eq!(run_sweep(&row).unwrap()["path"]["order"], "from_ends");
        for (key, value) in [
            ("twist", json!(0.5)),
            ("scale", json!(2.0)),
            ("path_extent", json!({"along_fraction": 0.5})),
        ] {
            let mut turned = row.clone();
            turned[key] = value;
            assert!(
                run_sweep(&turned).unwrap_err().contains("which way"),
                "{key}"
            );
        }
        let mut rail = sweep_row();
        rail["guide_rail"] = json!({"path": whole("s4")});
        let out = run_sweep(&rail).unwrap();
        assert_eq!(out["guide"]["path"]["curves"], json!(["m1", "m2"]));
        rail["guide_rail"]["extent"] = json!({"along_fraction": 0.5});
        assert!(run_sweep(&rail).unwrap_err().contains("guide"));
    }

    #[test]
    fn a_path_through_several_sketches_names_the_sketch_of_each_curve() {
        let mut row = sweep_row();
        row["path"] = json!({"kind": "sketch_chain", "value": [
            {"sketch": "s3", "curve": "l1"}, {"sketch": "s4", "curve": "m2"}]});
        assert_eq!(
            run_sweep(&row).unwrap()["path"],
            json!({"kind": "curves_of_sketches",
                "curves": [{"sketch": "s3", "curve": "l1"}, {"sketch": "s4", "curve": "m2"}],
                "path_direction": "as_listed"})
        );
        row["path"]["value"][1]["sketch"] = json!("s3");
        assert!(run_sweep(&row).unwrap_err().contains("does not hold"));
        row["path"]["value"][1]["sketch"] = json!("s9");
        assert!(run_sweep(&row).unwrap_err().contains("not handed over"));
        row["path"]["value"] = json!([]);
        assert!(run_sweep(&row).is_err());
    }

    #[test]
    fn a_path_of_edges_known_by_their_shape_hands_the_shapes_over() {
        let at = |x: f64, z: f64| json!({"x": x, "y": 0.0, "z": z});
        let mut row = sweep_row();
        row["path"] = json!({"kind": "wire_edges", "value": {"edges": [
            {"kind": "line", "start": at(0.0, 0.0), "end": at(10.0, 0.0)},
            {"kind": "arc", "center": at(10.0, 5.0), "normal": {"x": 0.0, "y": -1.0, "z": 0.0},
                "reference_direction": at(0.0, -1.0), "radius": 5.0,
                "start_angle": 0.0, "end_angle": 1.5}]}});
        let out = run_sweep(&row).unwrap();
        assert_eq!(out["path"]["kind"], "shapes");
        assert_eq!(out["path"]["path_direction"], "as_listed");
        assert_eq!(
            out["path"]["shapes"][0],
            json!({"kind": "line", "start": [0.0, 0.0, 0.0], "end": [10.0, 0.0, 0.0]})
        );
        assert_eq!(out["path"]["shapes"][1]["kind"], "arc");
        assert_eq!(out["path"]["shapes"][1]["to"], 1.5);
        row["path"]["value"]["edges"][1]["radius"] = Value::Null;
        assert!(run_sweep(&row).unwrap_err().contains("shape is not known"));
    }
}
