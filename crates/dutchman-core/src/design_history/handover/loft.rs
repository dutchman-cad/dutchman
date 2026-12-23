//! Lofts and sweeps: their sections, their paths, and how a sweep turns and scales its section.

use serde_json::{json, Map, Value};

use super::super::json::{kind, payload, rows, text, vector};
use super::geometry::number;
use super::{picks, steps, Source};

/// The names of the source's own options that the row keeps but does not describe.
pub(super) fn source_options(raw: &Value) -> Option<Vec<&str>> {
    let names: Vec<&str> = raw
        .get("native_options")?
        .as_object()?
        .keys()
        .map(String::as_str)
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
/// it runs is stated: it is for a single sketch curve, which runs from its start to its end.
fn path(source: &Source<'_>, id: &str, row: &Value) -> Result<(Value, bool), String> {
    let value = payload(row);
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
        let directed = curves.len() == 1;
        Ok((
            json!({"kind": "curves", "sketch": sketch, "curves": curves}),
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
            // A whole sketch has no stated order of curves, so one curve is all it can be.
            let mut own = source
                .curves
                .iter()
                .filter(|(_, curve)| {
                    text(curve, "sketch") == Some(sketch)
                        && curve.get("construction").and_then(Value::as_bool) != Some(true)
                })
                .map(|(name, _)| *name);
            match (own.next(), own.next()) {
                (Some(only), None) => along(sketch, vec![only]),
                _ => Err(
                    "its path is a whole sketch of several curves, and the order of \
                    its curves is not stated"
                        .to_owned(),
                ),
            }
        }
        Some("historical_edges") => {
            let edges = json!({"kind": "historical", "value": value});
            Ok((
                json!({"kind": "edges", "edges": picks::of_row(source, id, &edges, "edge")}),
                false,
            ))
        }
        Some("spatial_sketch_curves") => {
            Err("a path in a 3D sketch has no description in dutchman.history/1 yet".to_owned())
        }
        _ => Err("its path is not known".to_owned()),
    }
}

/// How much of a path or guide a sweep covers, on either side of its section.
fn extent(row: Option<&Value>) -> Value {
    row.map_or(Value::Null, |extent| {
        json!({"along_fraction": number(extent, "along_fraction"),
            "against_fraction": number(extent, "against_fraction")})
    })
}

fn sweep_section(source: &Source<'_>, id: &str, section: Option<&Value>) -> Result<Value, String> {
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
        _ => Err("a section the source gives by size has no description in \
            dutchman.history/1 yet"
            .to_owned()),
    }
}

pub(super) fn sweep(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let raw = payload(raw);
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
    if !directed && (partial.is_some() || twist.is_some() || scale.is_some()) {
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
        sweep_section(source, id, shape.get("section"))?,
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
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::design_history::{timeline::Order, Plan};

    /// A source with circle sketches `s1` and `s2`, a sketch `s3` of the line `l1`, and a sketch
    /// `s4` of two lines. The parameter `w` is 2.
    pub(in super::super) fn with_source<R>(run: impl FnOnce(&Source<'_>) -> R) -> R {
        let plan = Plan {
            design: json!({}),
            references: BTreeMap::new(),
            spatial_profiles: Default::default(),
            input_topologies: Vec::new(),
            proven_joins: BTreeMap::new(),
            target_producers: BTreeMap::new(),
            datum_inputs: BTreeSet::new(),
            unevaluated_blends: BTreeSet::new(),
            result_topologies: Vec::new(),
            order: Order {
                members: Vec::new(),
                refusals: BTreeMap::new(),
                rolled_back: BTreeSet::new(),
                scopes: Vec::new(),
            },
            features: BTreeMap::new(),
            sketch_features: BTreeMap::new(),
            owned: BTreeMap::new(),
            positions: BTreeMap::new(),
            owners: BTreeMap::new(),
        };
        let design = json!({});
        let sketch = |id: &str, curve: &str| json!({"id": id, "profiles": [[{"entity": curve}]]});
        let circle = |id: &str, sketch: &str, radius: f64| {
            json!({"id": id, "sketch": sketch, "construction": false,
                "geometry": {"kind": "circle", "center": {"u": 0.0, "v": 0.0}, "radius": radius}})
        };
        let line = |id: &str, sketch: &str| {
            json!({"id": id, "sketch": sketch, "construction": false,
                "geometry": {"kind": "line", "start": {"u": 0.0, "v": 0.0}, "end": {"u": 1.0, "v": 0.0}}})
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
            line("l1", "s3"),
            line("m1", "s4"),
            line("m2", "s4"),
        ];
        let values = BTreeMap::from([("w", 2.0)]);
        let unmoved = |_: &str, _: &str| true;
        let source = Source {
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
    fn guides_are_paths_and_a_whole_sketch_of_two_curves_is_refused() {
        let mut row = row();
        row["guidance"] = json!({"kind": "guides", "value": [
            {"kind": "sketch_curves", "value": {"sketch": "s3", "curves": ["l1"]}}]});
        let out = run_loft(&row, &raw(&solid_new())).unwrap();
        assert_eq!(
            out["guides"],
            json!([{"path": {"kind": "curves", "sketch": "s3", "curves": ["l1"]}}])
        );
        row["guidance"]["value"] = json!([{"kind": "sketch", "value": "s4"}]);
        assert!(run_loft(&row, &raw(&solid_new()))
            .unwrap_err()
            .contains("order"));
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

    #[test]
    fn a_sweep_states_section_path_turns_scale_and_guide() {
        let mut row = sweep_row();
        row["path_extent"] = json!({"along_fraction": 0.75});
        row["orientation"] = json!({"kind": "corrected_frenet"});
        row["twist"] = json!(1.5);
        row["scale"] = json!(2.0);
        row["transition"] = json!("right_corner");
        row["guide_rail"] = json!({"path": {"kind": "sketch", "value": "s3"},
            "extent": {"against_fraction": 0.25}});
        let out = run_sweep(&row).unwrap();
        assert_eq!(out["kind"], "sweep");
        assert_eq!(out["section"]["profile"]["kind"], "boundaries");
        assert_eq!(
            out["path"],
            json!({"kind": "curves", "sketch": "s3", "curves": ["l1"]})
        );
        assert_eq!(
            out["path_extent"],
            json!({"along_fraction": 0.75, "against_fraction": null})
        );
        assert_eq!(out["orientation"], json!({"kind": "minimum_twist"}));
        assert_eq!(out["twist"], json!({"value": 1.5, "unit": "rad"}));
        assert_eq!(out["end_scale"], 2.0);
        assert_eq!(out["transition"], "mitre");
        assert_eq!(out["guide"]["path"]["curves"], json!(["l1"]));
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
        assert!(out.get("guide").is_none());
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
        let mut row = sweep_row();
        row["path"] =
            json!({"kind": "sketch_curves", "value": {"sketch": "s4", "curves": ["m1", "m2"]}});
        let out = run_sweep(&row).unwrap();
        assert_eq!(out["path"]["curves"], json!(["m1", "m2"]));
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
        rail["guide_rail"] = json!({"path": {"kind": "sketch_curves",
            "value": {"sketch": "s4", "curves": ["m1", "m2"]}}, "extent": {"along_fraction": 0.5}});
        assert!(run_sweep(&rail).unwrap_err().contains("guide"));
        rail["guide_rail"].as_object_mut().unwrap().remove("extent");
        assert!(run_sweep(&rail).is_ok());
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
        .contains("3D"));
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
        row["twist"] = json!(1.0);
        assert!(run_sweep(&row).unwrap_err().contains("which way"));
    }
}
