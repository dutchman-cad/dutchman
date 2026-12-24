#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use dutchman_core::{Report, Severity};
use serde_json::json;

const RECORD: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#12";

fn design(operation: &Value) -> Value {
    json!({"features": [
        {"id": "f3d:model:feature#1", "native_ref": RECORD,
            "definition": {"operation": operation}},
        {"id": "f3d:model:feature#11", "definition": {"operation": operation}}]})
}

fn report(code: &str, detail: &str) -> Report {
    let mut report = Report::default();
    report.push_coded(Severity::Degraded, "source", code, detail);
    report
}

fn read_among(operation: &Value, code: &str, detail: &str, several: bool) -> Option<&'static str> {
    let (design, report) = (design(operation), report(code, detail));
    let step = |id: &str| reading(&json!({"id": id}), &design, report.losses(), several);
    if detail.contains("feature#1 ") || detail.contains(RECORD) {
        assert_eq!(step("f3d:model:feature#11"), None, "{code}");
    }
    step("f3d:model:feature#1")
}

fn read(operation: &Value, code: &str, detail: &str) -> Option<&'static str> {
    read_among(operation, code, detail, false)
}

fn extrude(end: &str) -> Value {
    json!({"kind": "extrude", "value": {"span": {"kind": "between",
        "start": {"kind": "at_origin"}, "end": {"kind": end, "value": {}}}}})
}

#[test]
fn a_loss_that_names_a_step_counts_for_that_step_alone() {
    for code in [
        "feature.profile-lengthened-line-assumed",
        "feature.extrude-direction-by-caps-assumed",
        "feature.revolve-axis-sense-assumed",
        "feature.rib-wall-control-assumed",
        "feature.face-recipe-own-name-assumed",
    ] {
        let code = format!("f3d/{code}");
        for detail in [
            "Extrude f3d:model:feature#1 is read so.".to_owned(),
            format!("Scope {RECORD} is read so."),
        ] {
            assert!(read(&extrude("amount"), &code, &detail).is_some(), "{code}");
        }
        assert_eq!(read(&extrude("amount"), &code, "Another step."), None);
        // A step of an inserted design has the insertion in its id.
        let inserted = "xref Bolt: Extrude f3d:bolt@model:feature#1 is read so.";
        assert_eq!(read(&extrude("amount"), &code, inserted), None, "{code}");
    }
}

/// What cadmpeg 0.7.12 gave without holding the step back stays as it was.
#[test]
fn a_reading_that_was_always_given_changes_nothing() {
    let whole = extrude("amount");
    let symmetric = json!({"kind": "extrude", "value": {"span": {"kind": "symmetric"}}});
    let loft = |condition: Value| {
        json!({"kind": "loft", "value": {"sections": [
            {"kind": "profile", "value": {"condition": condition}}]}})
    };
    let cylinder = "feature.cylinder-local-frame-assumed";
    let word = "feature.extrude-opaque-distance-word-assumed";
    let reads = format!("Extrude f3d:model:feature#1 reads the stored blind distance with an unspecified word at offset 90 (DR-819).");
    let kept = [
        (cylinder, &whole, format!("CylinderPrimitive {RECORD} uses the referenced support frame as its base frame (DR-813).")),
        (cylinder, &whole, format!("CylinderPrimitive {RECORD} composes its scope-local matrix after the referenced support (DR-813).")),
        (word, &whole, reads.clone()),
        ("feature.extrude-target-direction-assumed", &whole, "Extrude f3d:model:feature#1 travels by its stored direction reversal: its target is not read as a plane that the whole profile meets on one side of its start plane (DR-461).".to_owned()),
        ("feature.direction-frame-assumed", &whole, "feature f3d:model:feature#1: the vector of the direction is stated as stored, in the frame of the component that owns the feature, although its record names no locators (DR-4642).".to_owned()),
        ("feature.extrude-target-word-assumed", &whole, "Extrude f3d:model:feature#1 assumes that target word 0 of the first side selects the nearest place where the profile meets the target (DR-329).".to_owned()),
        ("feature.loft-end-condition-assumed", &loft(json!({"kind": "free"})), format!("Loft scope {RECORD} has a scope type of version 7.")),
    ];
    for (code, operation, detail) in &kept {
        assert_eq!(
            read(operation, &format!("f3d/{code}"), detail),
            None,
            "{detail}"
        );
    }
    let new = [
        (cylinder, &whole, format!("CylinderPrimitive {RECORD} takes the stored frame of a support placement whose inferred-axis bytes are nonzero (DR-813)."), PLACE),
        (word, &symmetric, reads, END),
        (word, &whole, "Extrude f3d:model:feature#1 assumes that its thin-wall block keeps its place behind the opaque distance word (DR-819).".to_owned(), END),
        ("feature.extrude-target-direction-assumed", &whole, "Extrude f3d:model:feature#1 travels to its target plane as its offset moves it across the start plane (DR-461).".to_owned(), DIRECTION),
        ("feature.direction-frame-assumed", &whole, "feature f3d:model:feature#1: the vector of the direction is taken from the frame of the component that its record names into that of the component that owns the feature (DR-4642).".to_owned(), DIRECTION),
        ("feature.extrude-target-word-assumed", &whole, "Extrude f3d:model:feature#1 assumes that target word 2 of the first side selects the farthest place where the profile meets the target (DR-329).".to_owned(), "at which place of its target it ends"),
        ("feature.loft-end-condition-assumed", &loft(json!({"kind": "tangent"})), format!("Loft scope {RECORD} has a scope type of version 7."), "how its ends leave their sections"),
    ];
    for (code, operation, detail, what) in &new {
        let found = read(operation, &format!("f3d/{code}"), detail);
        assert_eq!(found, Some(*what), "{detail}");
    }
    let detail = "feature f3d:model:feature#1: a note.";
    for code in [
        "f3d/feature.construction-name-composed",
        "f3d/feature.extrude-opposed-normal-assumed",
        "f3d/feature.sphere-placement-frame-assumed",
        "f3d/feature.box-support-frame-assumed",
        "f3d/feature.hole-through-all-assumed",
        "f3d/feature.extrude-start-offset-direction-assumed",
        "sldprt/feature.rib-wall-control-assumed",
    ] {
        assert_eq!(read(&whole, code, detail), None, "{code}");
    }
}

#[test]
fn the_named_bodies_of_a_hole_matter_only_among_several() {
    let hole = json!({"kind": "hole", "value": {}});
    let code = "f3d/feature.hole-participant-body-unverified";
    let detail =
        "feature f3d:model:feature#1: the participant group members [4] are read as whole bodies.";
    assert_eq!(read_among(&hole, code, detail, false), None);
    assert!(read_among(&hole, code, detail, true).is_some());
}

#[test]
fn a_loss_about_a_record_counts_for_the_steps_that_can_hold_it() {
    let own = "f3d/feature.face-recipe-own-name-assumed";
    let end = "Extrude termination f3d:operand#9 selects preceding face 4.";
    assert_eq!(read(&extrude("to_geometry"), own, end), Some(FACE_END));
    assert_eq!(read(&extrude("amount"), own, end), None);
    // The pick of a profile or a deleted face is settled elsewhere.
    let pick = "Face operand f3d:operand#9 selects preceding face 4.";
    assert_eq!(read(&extrude("to_geometry"), own, pick), None);

    let seeds = |entity: &str| {
        json!({"kind": "pattern", "value": {"seeds": {"picks": {"kind": "named", "value": [{
            "target": {"kind": "native", "value": {}}, "native": {"codec": "f3d"},
            "resolved": [{"kind": entity, "value": "f3d:entity#1"}]}]}}}})
    };
    let link = "f3d/geometry.body-link-length-assumed";
    assert!(read(&seeds("body"), link, "body operand f3d:operand#9: x").is_some());
    assert_eq!(
        read(&seeds("face"), link, "body operand f3d:operand#9: x"),
        None
    );

    let flange = |rule: &str| {
        json!({"kind": "sheet_metal", "value": {"kind": {"kind": "flange",
            "value": {"rule": rule}}}})
    };
    let values = "f3d/feature.sheet-metal-rule-values-assumed";
    let radius = "Each of the bend radius, the relief, corner and gap values and the K factor of version-0 sheet-metal rule f3d:rule#1 is read from the place that version 1 gives it (DR-93).";
    let thickness = "The thickness, in a record version above 1, of sheet-metal rule f3d:rule#1 is read from the place that version 1 gives it (DR-93).";
    assert_eq!(read(&flange("f3d:rule#1"), values, radius), Some(BEND));
    assert_eq!(read(&flange("f3d:rule#2"), values, radius), None);
    assert_eq!(read(&flange("f3d:rule#1"), values, thickness), None);
}

#[test]
fn a_step_whose_component_was_assumed_is_known() {
    let design = design(&extrude("amount"));
    let code = "f3d/scope.owner-position-assumed";
    let report = report(
        code,
        &format!("Scope {RECORD} names no owner collection of one component; its owner is assumed from the last component stored before it or from the bodies that it changes."),
    );
    let assumed = |id: &str| owner(&json!({"id": id}), &design, report.losses());
    assert!(assumed("f3d:model:feature#1") && !assumed("f3d:model:feature#11"));
}
