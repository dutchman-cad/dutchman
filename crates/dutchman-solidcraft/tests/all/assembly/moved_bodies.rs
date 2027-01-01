//! Writer checks for a sliced part with the steps carried from another component.
//! Only sketches, extrudes, and stored solids are needed, including on SolidCraft 0.18.2.
#![allow(clippy::disallowed_methods)]

use super::*;
use crate::kept_steps::{feature_id, synthetic_part, SCOPE};
use std::sync::Arc;

// The slice's stored body is a 10 mm cube at [20, 30, 0]. The source sketch was
// at the origin; its map is a quarter turn about Z followed by [30, 30, 0].
fn moved_part(wrong: bool) -> Model {
    fn shift(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                for (key, child) in fields {
                    if matches!(key.as_str(), "position" | "origin" | "center")
                        && child.get("x").is_some()
                    {
                        let x = child["x"].as_f64().unwrap();
                        let y = child["y"].as_f64().unwrap();
                        child["x"] = json!(30.0 - y);
                        child["y"] = json!(30.0 + x);
                    } else if matches!(
                        key.as_str(),
                        "direction" | "normal" | "u_axis" | "x_axis" | "y_axis" | "z_axis"
                    ) && child.get("x").is_some()
                    {
                        let x = child["x"].as_f64().unwrap();
                        let y = child["y"].as_f64().unwrap();
                        child["x"] = json!(-y);
                        child["y"] = json!(x);
                    } else {
                        shift(child);
                    }
                }
            }
            Value::Array(rows) => rows.iter_mut().for_each(shift),
            _ => {}
        }
    }
    let mut model = synthetic_part();
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    dutchman_core::state_parts::unshare(&mut wire);
    shift(&mut wire["geometry"]);
    let mut visiting = wire.clone();
    // The fixture's sketch holds a second square, which the stored cube does not have.
    visiting["design"]["sketches"][0]["loops"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    visiting["design"]["sketch_entities"]
        .as_array_mut()
        .unwrap()
        .truncate(4);
    let plane = &mut visiting["design"]["sketches"][0]["plane"]["resolved"];
    plane["origin"] = json!({"x": if wrong { 40.0 } else { 30.0 }, "y": 30.0, "z": 0.0});
    plane["x_axis"] = json!({"x": 0.0, "y": 1.0, "z": 0.0});
    plane["y_axis"] = json!({"x": -1.0, "y": 0.0, "z": 0.0});
    let paste = json!({"id": feature_id(2), "name": "Pasted", "component": SCOPE,
        "definition": {"operation": {"kind": "stored", "value": {
            "bodies": ["synthetic:cube:body#0"], "tessellations": [],
            "origin": {"kind": "base"}, "native_options": {}, "source_settings": {}}}}});
    wire["design"]["features"] = json!([paste.clone()]);
    wire["design"]["sketches"] = json!([]);
    wire["design"]["sketch_entities"] = json!([]);
    wire["design"]["containers"][0]["value"]["members"] = json!([
        {"kind": "feature", "value": feature_id(2)}]);
    let mut followed = paste;
    followed["definition"]["operation"]["value"]["bodies"] = json!([]);
    let moved = dutchman_core::design_history::moved_body::Moved {
        from: ["synthetic:before:body#0".to_owned()].into(),
        to: ["synthetic:cube:body#0".to_owned()].into(),
        all: ["synthetic:cube:body#0".to_owned()].into(),
        by: [
            [0.0, -1.0, 0.0, 30.0],
            [1.0, 0.0, 0.0, 30.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    };
    followed["definition"]["operation"]["value"]["source_settings"] = json!({
        "dutchman:moved_bodies": {"kind": "text", "value": {"kind": "literal",
            "value": serde_json::to_string(&moved).unwrap()}}});
    visiting["design"]["features"]
        .as_array_mut()
        .unwrap()
        .push(followed);
    visiting["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "feature", "value": feature_id(2)}));
    for document in [&mut wire, &mut visiting] {
        document["design"]["scopes"][0]["current"][0]["at"] = json!({
            "kind": "after", "value": {"kind": "feature", "value": feature_id(2)}});
    }
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.configuration_geometry.insert(
        dutchman_core::WITH_VISITING_STEPS.to_owned(),
        Arc::new(dutchman_core::ir_wire::from_value(visiting).unwrap()),
    );
    model
}

/// What the writer says of the carried steps when they are the part's only history.
fn carried_alone(wrong: bool, cli: &Path) -> Vec<dutchman_core::Loss> {
    let mut part = moved_part(wrong);
    let carried = part
        .configuration_geometry
        .remove(dutchman_core::WITH_VISITING_STEPS)
        .unwrap();
    part.ir = carried.as_ref().clone().into();
    let mut report = Report::default();
    SolidCraftWriter::new()
        .verification(Verification::With(cli.to_path_buf()))
        .write(&part, &mut Vec::new(), &mut report)
        .unwrap();
    report.losses().to_vec()
}

fn check(wrong: bool) {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os(CLI_ENV).map(PathBuf::from) else {
        eprintln!("skipped: set {CLI_ENV} to replay the moved part");
        return;
    };
    // The steps of other components are tried only for a part of an assembly.
    let mut model = placed_twice();
    let assembly = model.assembly.as_mut().unwrap();
    assembly.parts = vec![moved_part(wrong)].into();
    assembly.placements.truncate(1);
    let mut bytes = Vec::new();
    let mut report = Report::default();
    SolidCraftWriter::new()
        .verification(Verification::With(cli.clone()))
        .write(&model, &mut bytes, &mut report)
        .unwrap();
    assert_eq!(
        report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("history/visiting-step-unmatched")),
        wrong,
        "{:?}\nwith the carried steps alone: {:?}",
        report.losses(),
        carried_alone(wrong, &cli)
    );
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let doc: Value = serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    assert_eq!(
        doc["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step["type"] == "extrude" && step["suppressed"] != true),
        !wrong,
        "{doc}"
    );
    let bodies = evaluate(&cli, &bytes);
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    let body = &bodies[0];
    assert!((body["volume_mm3"].as_f64().unwrap() - 1000.0).abs() < 1e-3);
    for (axis, expected) in [25.0, 35.0, 5.0].into_iter().enumerate() {
        assert!(
            (body["center_of_mass"][axis].as_f64().unwrap() - expected).abs() < 1e-3,
            "{body}"
        );
    }
}

#[test]
fn moved_body_keeps_editable_steps_at_the_stored_place() {
    check(false);
}

#[test]
fn wrong_move_map_keeps_the_stored_solid() {
    check(true);
}
