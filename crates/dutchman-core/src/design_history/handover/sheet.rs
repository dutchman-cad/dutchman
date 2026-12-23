//! Sheet-metal steps: a base flange, an edge flange, an attached plate, and its bend.
//!
//! The rows come from `design_history/sheet.rs`. A step with a size, an edge, or a profile plane
//! we can't resolve is refused, so it stays `unread` with the reason and never half-described.

use serde_json::{json, Value};

use super::super::json::{kind, payload, text};
use super::geometry::{field3, number, P3};
use super::{picks, steps, Source};

/// The design's own operands of the step, where its sizes are bound to parameters.
fn given(raw: &Value) -> &Value {
    payload(raw).pointer("/kind/value").unwrap_or(&Value::Null)
}

/// The projection defers options it does not read. A step that has any can't be rebuilt from
/// what is handed over.
fn complete(row: &Value) -> Result<(), String> {
    if row.get("unread_sheet_options").is_some() {
        return Err(
            "it has sheet-metal options that are not read, so it can't be rebuilt from what is stated"
                .to_owned(),
        );
    }
    Ok(())
}

/// A size the step must state.
fn size(
    source: &Source<'_>,
    row: &Value,
    key: &str,
    unit: &str,
    stated: Option<&Value>,
    what: &str,
) -> Result<Value, String> {
    let value = number(row, key).ok_or_else(|| format!("its {what} is not stated"))?;
    Ok(source.dimension(value, unit, stated))
}

/// A size the design may leave to the sheet's rule: `null` when it states none.
fn optional(
    source: &Source<'_>,
    row: &Value,
    key: &str,
    unit: &str,
    stated: Option<&Value>,
) -> Value {
    number(row, key).map_or(Value::Null, |value| source.dimension(value, unit, stated))
}

/// The normal of the sketch a profile lies in, which the side of a thickness is counted against.
fn normal(source: &Source<'_>, profile: &Value) -> Result<P3, String> {
    steps::profile_sketch(profile)
        .and_then(|sketch| source.sketches.get(sketch))
        .and_then(|sketch| sketch.pointer("/placement/frame"))
        .and_then(|frame| field3(frame, "normal"))
        .ok_or_else(|| "the plane of its profile is not resolved".to_owned())
}

fn side(row: &Value) -> Result<&'static str, String> {
    match text(row, "side") {
        Some("forward") => Ok("along_normal"),
        Some("reverse") => Ok("against_normal"),
        Some("symmetric") => Ok("symmetric"),
        _ => Err("which side of its profile the thickness lies on is not stated".to_owned()),
    }
}

/// The edges a step is built on. Each must be found on the stored shape before the step.
fn edges(source: &Source<'_>, id: &str, selection: Option<&Value>) -> Result<Vec<Value>, String> {
    let selection = selection.ok_or("its edges are not stated")?;
    let found = picks::of_row(source, id, selection, "edge");
    if found.is_empty() || found.iter().any(|e| text(e, "known") != Some("stored")) {
        return Err(
            "an edge it is built on is not on the shape the file stores from before this step"
                .to_owned(),
        );
    }
    Ok(found)
}

/// The first sheet: a closed profile given a thickness.
pub(super) fn base_flange(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    complete(row)?;
    let given = given(raw);
    let selected = row.get("profile").ok_or("its profile is not stated")?;
    let profile = steps::profile(source, id, selected)?;
    let normal = normal(source, selected)?;
    let thickness = size(
        source,
        row,
        "thickness",
        "mm",
        given.get("thickness"),
        "thickness",
    )?;
    Ok(
        json!({"kind": "sheet_base", "profile": profile, "normal": normal,
        "thickness": thickness, "side": side(row)?,
        "bend_radius": optional(source, row, "bend_radius", "mm", None),
        "k_factor": number(row, "neutral_factor")}),
    )
}

/// A wall grown from sheet edges.
pub(super) fn edge_flange(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    complete(row)?;
    let given = given(raw);
    let edges = edges(source, id, row.get("edges"))?;
    let height = row
        .get("height")
        .filter(|height| kind(height) == Some("distance"))
        .and_then(|height| number(height, "value"))
        .ok_or("its height is not a distance")?;
    let from = match text(row, "height_datum") {
        Some("outer_faces") => "outer_sharp",
        Some("inner_faces") => "inner_sharp",
        _ => return Err("which line its height is counted from is not stated".to_owned()),
    };
    let position = match text(row, "bend_position") {
        Some("inside") => "material_inside",
        Some("outside") => "material_outside",
        _ => return Err("where its bend lies against the picked edge is not stated".to_owned()),
    };
    if row.pointer("/width/kind").and_then(Value::as_str) != Some("full_edge") {
        return Err("it does not run along the whole edge".to_owned());
    }
    Ok(json!({"kind": "sheet_edge_flange", "edges": edges,
        "height": source.dimension(height, "mm", given.pointer("/height/value")),
        "height_from": from,
        "angle": size(source, row, "angle", "rad", given.get("angle"), "angle")?,
        "bend_radius": size(source, row, "bend_radius", "mm", given.pointer("/bend/radius"),
            "inside bend radius")?,
        "bend_position": position,
        "thickness": optional(source, row, "thickness", "mm", None),
        "k_factor": number(row, "neutral_factor")}))
}

/// A flat plate to be joined to sheet edges by the bend that follows it.
pub(super) fn attached_plate(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    complete(row)?;
    let selected = row.get("profile").ok_or("its profile is not stated")?;
    let profile = steps::profile(source, id, selected)?;
    let normal = normal(source, selected)?;
    let thickness = size(
        source,
        row,
        "thickness",
        "mm",
        given(raw).get("thickness"),
        "thickness",
    )?;
    Ok(
        json!({"kind": "sheet_attached_plate", "profile": profile, "normal": normal,
        "thickness": thickness, "side": side(row)?,
        "edges": edges(source, id, row.get("attachment"))?}),
    )
}

/// The bend that joins an attached plate to sheet edges.
pub(super) fn bend(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    complete(row)?;
    let given = given(raw);
    let plate = text(row, "plate").ok_or("the plate it joins is not stated")?;
    let relief = match row.get("relief") {
        None => Value::Null,
        Some(relief) => {
            let form = text(relief, "form").ok_or("the form of its relief is not stated")?;
            let mut sizes = serde_json::Map::new();
            sizes.insert("form".into(), json!(form));
            for (key, what) in [
                ("width", "relief width"),
                ("depth", "relief depth"),
                ("minimum_remnant", "relief remnant"),
                ("seam_gap", "relief seam gap"),
            ] {
                let stated = given.pointer(&format!("/relief/{key}"));
                sizes.insert(key.into(), size(source, relief, key, "mm", stated, what)?);
            }
            Value::Object(sizes)
        }
    };
    let transition = match row.get("transition") {
        None => Value::Null,
        Some(transition) => {
            let form =
                text(transition, "form").ok_or("the form of its transition is not stated")?;
            let radius = size(
                source,
                transition,
                "radius",
                "mm",
                given.get("transition_radius"),
                "transition radius",
            )?;
            json!({"form": form, "radius": radius})
        }
    };
    Ok(json!({"kind": "sheet_bend", "plate": plate,
        "edges": edges(source, id, row.get("attachment"))?,
        "inside_radius": size(source, row, "inside_radius", "mm", given.get("inside_radius"),
            "inside bend radius")?,
        "relief": relief, "transition": transition}))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::Plan;
    use super::*;
    use std::collections::BTreeMap;

    const STEP: &str = "step";

    fn plan(with_edge: bool) -> Plan {
        let mut plan = Plan::new(&json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]}))
        .unwrap();
        let mut state = json!({"id":"state","input_of":STEP,"edges":["e1"]});
        if with_edge {
            state["edge_geometry"] = json!([{"edge":"e1","curve_kind":"line",
                "start":{"x":0.0,"y":0.0,"z":0.0},"end":{"x":10.0,"y":0.0,"z":0.0},
                "tangent":{"x":1.0,"y":0.0,"z":0.0},"interior":{"x":5.0,"y":0.0,"z":0.0},
                "faces":[]}]);
        }
        plan.input_topologies.push(state);
        plan
    }

    fn with_source<T>(plan: &Plan, run: impl FnOnce(&Source<'_>) -> T) -> T {
        let design = Value::Null;
        let values = BTreeMap::from([("h", 12.0)]);
        let unmoved = |_: &str, _: &str| false;
        let sketch = json!({"id":"s1","placement":{"frame":{
            "origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0},
            "u_axis":{"x":1.0,"y":0.0,"z":0.0}}}});
        let source = Source {
            design: &design,
            plan,
            unmoved: &unmoved,
            sketches: BTreeMap::from([("s1", &sketch)]),
            curves: BTreeMap::new(),
            values: &values,
        };
        run(&source)
    }

    fn lit(value: f64) -> Value {
        json!({"kind":"literal","value":value})
    }

    fn edges() -> Value {
        json!({"kind":"historical","value":{"state":"state","edges":["e1"]}})
    }

    fn base_row() -> Value {
        json!({"profile":{"kind":"sketch_entities","value":{"sketch":"s1","entities":["c"]}},
            "thickness":1.5,"side":"reverse","bend_radius":2.0,"neutral_factor":0.4})
    }

    fn flange_row() -> Value {
        json!({"edges":edges(),"height":{"kind":"distance","value":12.0},"angle":1.5,
            "width":{"kind":"full_edge"},"height_datum":"inner_faces","bend_position":"inside",
            "bend_radius":2.0})
    }

    fn raw(kind: &str, value: Value) -> Value {
        json!({"kind":"sheet_metal","value":{"kind":{"kind":kind,"value":value}}})
    }

    #[test]
    fn a_base_flange_states_its_thickness_side_and_rule_values() {
        let raw = raw(
            "wall",
            json!({"thickness":{"kind":"parameter","value":"t"}}),
        );
        let out = with_source(&plan(true), |s| base_flange(s, STEP, &base_row(), &raw)).unwrap();
        assert_eq!(out["kind"], "sheet_base");
        assert_eq!(out["normal"], json!([0.0, 0.0, 1.0]));
        assert_eq!(out["side"], "against_normal");
        assert_eq!(out["thickness"]["value"], 1.5);
        assert_eq!(out["bend_radius"]["value"], 2.0);
        assert_eq!(out["k_factor"], 0.4);
        assert_eq!(out["profile"]["kind"], "curves");
        // A rule that states nothing leaves null, not a guess.
        let mut row = base_row();
        for key in ["bend_radius", "neutral_factor"] {
            row.as_object_mut().unwrap().remove(key);
        }
        let out = with_source(&plan(true), |s| base_flange(s, STEP, &row, &raw)).unwrap();
        assert_eq!(out["bend_radius"], Value::Null);
        assert_eq!(out["k_factor"], Value::Null);
    }

    #[test]
    fn a_base_flange_refuses_what_it_cannot_state() {
        let raw = raw("wall", json!({}));
        for (key, value, reason) in [
            ("thickness", Value::Null, "thickness"),
            ("side", Value::Null, "side"),
            ("unread_sheet_options", json!(true), "options"),
            (
                "profile",
                json!({"kind":"sketch_entities","value":{"sketch":"other","entities":[]}}),
                "plane",
            ),
        ] {
            let mut row = base_row();
            if value.is_null() {
                row.as_object_mut().unwrap().remove(key);
            } else {
                row[key] = value;
            }
            let why = with_source(&plan(true), |s| base_flange(s, STEP, &row, &raw)).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn an_edge_flange_says_what_its_height_and_bend_are_measured_from() {
        let raw = raw(
            "flange",
            json!({"height":{"kind":"distance","value":
            {"kind":"parameter","value":"h"}},"angle":lit(1.5)}),
        );
        let out = with_source(&plan(true), |s| edge_flange(s, STEP, &flange_row(), &raw)).unwrap();
        assert_eq!(out["kind"], "sheet_edge_flange");
        assert_eq!(out["edges"][0]["known"], "stored");
        assert_eq!(out["height"]["value"], 12.0);
        assert_eq!(out["height"]["parameter"], "h");
        assert_eq!(out["height_from"], "inner_sharp");
        assert_eq!(out["bend_position"], "material_inside");
        assert_eq!(out["angle"], json!({"value":1.5,"unit":"rad"}));
        assert_eq!(out["bend_radius"]["value"], 2.0);
        assert_eq!(out["thickness"], Value::Null);
        assert_eq!(out["k_factor"], Value::Null);
        let mut row = flange_row();
        row["height_datum"] = json!("outer_faces");
        row["bend_position"] = json!("outside");
        row["neutral_factor"] = json!(0.33);
        let out = with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).unwrap();
        assert_eq!(out["height_from"], "outer_sharp");
        assert_eq!(out["bend_position"], "material_outside");
        assert_eq!(out["k_factor"], 0.33);
    }

    #[test]
    fn an_edge_flange_refuses_a_missing_size_edge_or_rule() {
        let raw = raw("flange", json!({}));
        for key in [
            "height",
            "angle",
            "width",
            "height_datum",
            "bend_position",
            "bend_radius",
        ] {
            let mut row = flange_row();
            row.as_object_mut().unwrap().remove(key);
            assert!(
                with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).is_err(),
                "{key}"
            );
        }
        let mut row = flange_row();
        row["unread_sheet_options"] = json!(true);
        assert!(with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).is_err());
        // The stored shape holds no geometry for the picked edge.
        let why =
            with_source(&plan(false), |s| edge_flange(s, STEP, &flange_row(), &raw)).unwrap_err();
        assert!(why.contains("edge"), "{why}");
    }

    #[test]
    fn an_attached_plate_and_its_bend_name_each_other() {
        let plate_row = json!({"profile":{"kind":"sketch","value":"s1"},"thickness":2.0,
            "side":"forward","attachment":edges()});
        let out = with_source(&plan(true), |s| {
            attached_plate(s, STEP, &plate_row, &raw("attached_plate", json!({})))
        });
        // The sketch row of the test has no closed boundaries, so the plate is refused whole.
        assert!(out.is_err());
        let bend_row = json!({"plate":"plate-1","attachment":edges(),"inside_radius":1.0,
            "relief":{"form":"style_default","width":2.0,"depth":3.0,"minimum_remnant":0.5,
                "seam_gap":0.1},
            "transition":{"form":"style_default","radius":0.0}});
        let out = with_source(&plan(true), |s| {
            bend(s, STEP, &bend_row, &raw("attached_bend", json!({})))
        })
        .unwrap();
        assert_eq!(out["kind"], "sheet_bend");
        assert_eq!(out["plate"], "plate-1");
        assert_eq!(out["inside_radius"]["value"], 1.0);
        assert_eq!(out["relief"]["depth"]["value"], 3.0);
        assert_eq!(out["relief"]["form"], "style_default");
        assert_eq!(out["transition"]["radius"]["value"], 0.0);
        let mut row = bend_row.clone();
        row["relief"].as_object_mut().unwrap().remove("seam_gap");
        assert!(with_source(&plan(true), |s| bend(
            s,
            STEP,
            &row,
            &raw("attached_bend", json!({}))
        ))
        .is_err());
        let mut row = bend_row;
        row.as_object_mut().unwrap().remove("plate");
        assert!(with_source(&plan(true), |s| bend(
            s,
            STEP,
            &row,
            &raw("attached_bend", json!({}))
        ))
        .is_err());
    }

    #[test]
    fn an_attached_plate_states_its_normal_and_side() {
        let row = json!({"profile":{"kind":"sketch_entities","value":{"sketch":"s1","entities":["c"]}},
            "thickness":2.0,"side":"symmetric","attachment":edges()});
        let out = with_source(&plan(true), |s| {
            attached_plate(s, STEP, &row, &raw("attached_plate", json!({})))
        })
        .unwrap();
        assert_eq!(out["kind"], "sheet_attached_plate");
        assert_eq!(out["side"], "symmetric");
        assert_eq!(out["thickness"]["value"], 2.0);
        assert_eq!(out["edges"].as_array().unwrap().len(), 1);
    }
}
