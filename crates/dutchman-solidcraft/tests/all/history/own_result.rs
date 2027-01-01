//! An unequal chamfer the final body no longer shows, read from the state stored after it.

use super::*;

const UNPROVEN_SIDE: &str = "which face takes the distance cannot be proven yet";

/// The chamfered cube's history with the plain cube as its final body, and `stored` states of
/// the design after the chamfer, each `(status of its base, records)`.
fn chamfer_lost_from_the_final_body(spec: &Value, records: &Value, stored: &[&str]) -> Model {
    let mut model = chamfered_cube(spec.clone(), None);
    let mut wire = serde_json::to_value(&model.ir).unwrap();
    let scope = wire["design"]["scopes"][0]["definition"].clone();
    let root = wire["design"]["scopes"][0]["roots"][0].clone();
    let chamfer = wire["design"]["features"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["id"]
        .clone();
    let position = json!({"kind":"after","value":{"kind":"feature","value":chamfer}});
    let evaluations = wire["design"]["evaluations"].as_array_mut().unwrap();
    evaluations.retain(|evaluation| evaluation["of"]["value"] != position);
    for (i, base) in stored.iter().enumerate() {
        let mut base_of = json!({"kind":"empty"});
        // A state stated from a stale one, at a position of its own.
        if *base == "stale" {
            let id = "test:own:evaluation#base";
            let mut nothing = records.clone();
            for rows in nothing.as_object_mut().unwrap().values_mut() {
                *rows = json!([]);
            }
            evaluations.push(json!({"id":id,"scope":scope,"status":"stale",
                "of":{"kind":"state","value":{"kind":"start","value":root}},
                "content":{"base":{"kind":"empty"},"delta":{"records":nothing,"removed":[],
                    "names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}}));
            base_of = json!({"kind":"evaluation","value":id});
        }
        evaluations.push(
            json!({"id":format!("test:own:evaluation#{i}"),"scope":scope,
            "status":"current","of":{"kind":"state","value":position},
            "content":{"base":base_of,"delta":{"records":records,"removed":[],"names":[],
                "owners":{},"members":{},"instance_bodies":[],"poses":[]}}}),
        );
    }
    evaluations.sort_by_key(|row| row["id"].as_str().unwrap().to_owned());
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    // Stored states are read from Fusion designs only.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    let format = dutchman_core::Format::FusionArchive;
    let source = dutchman_core::read(format, &fixture, &mut Report::default()).unwrap();
    model.ir.source.clone_from(&source.ir.source);
    model
}

#[test]
fn a_chamfer_the_final_body_lost_takes_its_side_from_the_stored_state_that_is_evidence() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let spec = json!({"kind": "two_distances", "first": 1.0, "second": 3.0});
    let cut = chamfered_cube(spec.clone(), Some((3.0, 1.0)));
    let records = serde_json::to_value(&cut.ir.geometry).unwrap();
    let writer = SolidCraftWriter::new()
        .verification(Verification::Off)
        .replay(Verification::With(cli));
    let kept = |document: &Value| {
        document["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["type"] == "chamfer" && f["suppressed"] != true)
    };
    let model = chamfer_lost_from_the_final_body(&spec, &records, &["empty"]);
    let (document, report) = convert(&model, &writer);
    assert!(kept(&document), "{report:?} {document}");

    let inferred = |model: &Model| {
        let definition = model.ir.design.scopes[0].definition.as_str().to_owned();
        let feature = model.ir.design.features.last().unwrap().id.as_str();
        let mut report = Report::default();
        report.push_coded(
            Severity::Info,
            "f3d/history.state-inferred",
            "f3d/history.state-inferred",
            format!("scope {definition}: the state after feature {feature} is taken to be state 4"),
        );
        report
    };
    let cases = [
        (&["empty"][..], true, "a state the reader inferred"),
        (&["stale"][..], false, "a state on a stale one"),
        (&["empty", "empty"][..], false, "two states at one position"),
        (&[][..], false, "no state"),
    ];
    for (stored, assumed, case) in cases {
        let model = chamfer_lost_from_the_final_body(&spec, &records, stored);
        let report = if assumed {
            inferred(&model)
        } else {
            Report::default()
        };
        let (document, report) = convert_reporting(&model, &writer, report);
        assert!(!kept(&document), "{case}: {document}");
        assert!(
            history_line(&report).contains(UNPROVEN_SIDE),
            "{case}: {report:?}"
        );
    }
}

#[test]
fn a_later_difference_costs_no_step_before_a_chamfer_sided_from_its_stored_state() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft() else { return };
    let spec = json!({"kind": "two_distances", "first": 1.0, "second": 3.0});
    let cut = chamfered_cube(spec.clone(), Some((3.0, 1.0)));
    let records = serde_json::to_value(&cut.ir.geometry).unwrap();
    // The final body is the plain cube, so the finished replay differs from it.
    let model = chamfer_lost_from_the_final_body(&spec, &records, &["empty"]);
    let writer = SolidCraftWriter::new()
        .verification(Verification::With(cli.clone()))
        .replay(Verification::With(cli.clone()));
    let (document, report) = convert(&model, &writer);
    let features = document["features"].as_array().unwrap();
    let extrude = features.iter().find(|f| f["type"] == "extrude");
    let extrude = extrude.unwrap_or_else(|| panic!("{report:?} {document}"));
    // Before 0.40 there is no Remove, so a partial history's steps stand suppressed beside the
    // imported shape.
    let suppressed = release(&cli) < dutchman_solidcraft::SolidCraftVersion::V0_40_0;
    assert_eq!(
        extrude["suppressed"] == true,
        suppressed,
        "{report:?} {document}"
    );
}
