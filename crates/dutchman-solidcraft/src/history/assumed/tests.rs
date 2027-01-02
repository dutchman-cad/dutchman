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

fn read_among(
    operation: &Value,
    code: &str,
    detail: &str,
    written: Written,
) -> Option<&'static str> {
    let (design, report) = (design(operation), report(code, detail));
    let step = |id: &str| {
        reading(
            &json!({"id": id}),
            &design,
            &Losses::of(report.losses()),
            written,
        )
    };
    if detail.contains("feature#1 ") || detail.contains(RECORD) {
        assert_eq!(step("f3d:model:feature#11"), None, "{code}");
    }
    step("f3d:model:feature#1")
}

fn read(operation: &Value, code: &str, detail: &str) -> Option<&'static str> {
    read_among(operation, code, detail, Written::default())
}

fn extrude(end: &str) -> Value {
    json!({"kind": "extrude", "value": {"span": {"kind": "between",
        "start": {"kind": "at_origin"}, "end": {"kind": end, "value": {}}}}})
}

#[test]
fn an_end_without_the_faces_beside_it_has_to_be_proved() {
    let mut design = design(&extrude("to_geometry"));
    let step = |design: &Value, id: &str| {
        let written = Written::default();
        reading(&json!({"id": id}), design, &Losses::of(&[]), written)
    };
    assert_eq!(step(&design, "f3d:model:feature#1"), None);
    design["features"][0][NEIGHBORS_LEFT_OUT] = json!(true);
    assert_eq!(step(&design, "f3d:model:feature#1"), Some(FACE_END));
    assert_eq!(step(&design, "f3d:model:feature#11"), None);
}

#[test]
fn a_loss_that_names_a_step_counts_for_that_step_alone() {
    for code in [
        "feature.profile-lengthened-line-assumed",
        "feature.extrude-direction-by-caps-assumed",
        "feature.revolve-axis-sense-assumed",
        "feature.rib-wall-control-assumed",
        "feature.face-recipe-own-name-assumed",
        "feature.extrude-profile-member-assumed",
        "feature.profile-changed-curve-assumed",
        "feature.hole-direction-control-assumed",
        "feature.draft-earlier-control-assumed",
        "feature.mirror-plane-frame-assumed",
        "feature.mirror-plane-stored-frame-assumed",
        "feature.mirror-plane-result-assumed",
        "feature.extrude-profile-cap-assumed",
        "feature.profile-line-direction-assumed",
        "feature.extrude-prefix-byte-assumed",
        "feature.revolve-axis-transition-assumed",
        "feature.revolve-axis-stored-line-assumed",
        "feature.working-body-slot-assumed",
        "feature.operand-set-incomplete",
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
    let reads = "Extrude f3d:model:feature#1 reads the stored blind distance with an unspecified word at offset 90 (DR-819).".to_owned();
    let kept = [
        (cylinder, &whole, format!("CylinderPrimitive {RECORD} uses the referenced support frame as its base frame (DR-813).")),
        (cylinder, &whole, format!("CylinderPrimitive {RECORD} composes its scope-local matrix after the referenced support (DR-813).")),
        (word, &whole, reads.clone()),
        ("feature.extrude-profile-group-union-assumed", &whole, "1 extrude profile group(s) compose multiple same-sketch region operands as the union of their regions (DR-165). Records: Feature f3d:model:feature#1.".to_owned()),
        ("feature.profile-coincident-direction-assumed", &whole, "Feature f3d:model:feature#1 selects a profile that depends on the member flags of an edge of coincident curves: a selected ring has such an edge, or a ring with such an edge has the curves of a member list.".to_owned()),
        ("feature.extrude-face-extend-assumed", &whole, "Extrude f3d:model:feature#1 assumes that face-extend option 1 ends it at the selected face alone, extended past its bounds (DR-4774).".to_owned()),
        ("feature.extrude-target-direction-assumed", &whole, "Extrude f3d:model:feature#1 travels by its stored direction reversal: its target is not read as a plane that the whole profile meets on one side of its start plane (DR-461).".to_owned()),
        ("feature.direction-frame-assumed", &whole, "feature f3d:model:feature#1: the vector of the direction is stated as stored, in the frame of the component that owns the feature, although its record names no locators (DR-4642).".to_owned()),
        ("feature.extrude-target-word-assumed", &whole, "Extrude f3d:model:feature#1 assumes that target word 0 of the first side selects the nearest place where the profile meets the target (DR-329).".to_owned()),
        ("feature.loft-end-condition-assumed", &loft(json!({"kind": "free"})), format!("Loft scope {RECORD} has a scope type of version 7.")),
        ("feature.extrude-profile-member-assumed", &whole, "Extrude f3d:model:feature#1: the profile has the further group members [7]; the wall location is read as a side of the chain of Sketch curves, and these are no curves of that chain (DR-4607).".to_owned()),
        ("feature.hole-start-face-assumed", &whole, "feature f3d:model:feature#1: its start face is the one plane face of its input state that holds its positions and faces against its drilling direction; its face selection has no resolved historical face, and its transition does not state the face.".to_owned()),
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
        ("feature.extrude-profile-group-union-assumed", &whole, "Feature f3d:model:feature#1 is read to extrude the regions of 2 of its 2 Sketch-profile operands together; the operands name several Sketches (DR-165).".to_owned(), REGION),
        ("feature.profile-coincident-direction-assumed", &whole, "Feature f3d:model:feature#1 reads its Sketch-profile operand 40 from rings that name several curves along one edge; one of these curves runs as its flag states, and the flags of the others are not used (DR-124).".to_owned(), REGION),
        (word, &whole, "Extrude f3d:model:feature#1 assumes that its thin-wall block keeps its place behind the opaque distance word (DR-819).".to_owned(), END),
        ("feature.extrude-target-direction-assumed", &whole, "Extrude f3d:model:feature#1 travels to its target plane as its offset moves it across the start plane (DR-461).".to_owned(), DIRECTION),
        ("feature.direction-frame-assumed", &whole, "feature f3d:model:feature#1: the vector of the direction is taken from the frame of the component that its record names into that of the component that owns the feature (DR-4642).".to_owned(), DIRECTION),
        ("feature.extrude-target-word-assumed", &whole, "Extrude f3d:model:feature#1 assumes that target word 2 of the first side selects the farthest place where the profile meets the target (DR-329).".to_owned(), "at which place of its target it ends"),
        ("feature.hole-start-face-assumed", &whole, "feature f3d:model:feature#1: its start face is the one plane face of its input state that holds its positions, faces against its drilling direction, and is replaced by its transition with a face on the same surface; its face selection has no resolved historical face.".to_owned(), FACE_END),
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
        "f3d/feature.hole-start-face-assumed",
        "f3d/feature.draft-sides-assumed",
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
    assert_eq!(read_among(&hole, code, detail, Written::default()), None);
    let several = Written {
        several: true,
        ..Written::default()
    };
    assert!(read_among(&hole, code, detail, several).is_some());
}

#[test]
fn a_loss_about_a_record_counts_for_the_steps_that_can_hold_it() {
    let own = "f3d/feature.face-recipe-own-name-assumed";
    let end = "Extrude termination f3d:operand#9 selects preceding face 4.";
    assert_eq!(read(&extrude("to_geometry"), own, end), Some(FACE_END));
    assert_eq!(read(&extrude("amount"), own, end), None);
    // A face operand can be the start or the end of an extrude, or a deleted face.
    let pick = "Face operand f3d:operand#9 selects preceding face 4.";
    assert_eq!(read(&extrude("to_geometry"), own, pick), Some(FACE_END));
    let from_face = json!({"kind": "extrude", "value": {"origin": {"kind": "faces"}}});
    assert_eq!(read(&from_face, own, pick), Some(FACE_END));
    assert_eq!(read(&extrude("amount"), own, pick), None);
    // Faces kept from before, and an end that names its own extrude.
    for other in [
        "Extrude termination f3d:operand#9 selects preceding faces [4, 5] by the names of the first prefix operand of its recipe; no complete face boundary confirms the selection, and no stored cap confirms it alone.",
        "feature f3d:model:feature#7: a side of the extent ends at face 4 of state 2 of BREP stream x.",
    ] {
        assert_eq!(read(&extrude("to_geometry"), own, other), None, "{other}");
    }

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
    let assumed = |id: &str| owner(&json!({"id": id}), &design, &Losses::of(report.losses()));
    assert!(assumed("f3d:model:feature#1") && !assumed("f3d:model:feature#11"));
}

/// A text cadmpeg words anew may stand for a new reading, whatever the code said before.
#[test]
fn an_unknown_text_of_a_shared_code_counts() {
    let blind = extrude("amount");
    let loft = json!({"kind": "loft", "value": {"sections": [
        {"kind": "profile", "value": {"condition": {"kind": "worded anew"}}}]}});
    let bare = json!({"kind": "loft"});
    for (code, operation) in [
        ("feature.cylinder-local-frame-assumed", &blind),
        ("feature.extrude-opaque-distance-word-assumed", &blind),
        ("feature.extrude-target-direction-assumed", &blind),
        ("feature.extrude-target-word-assumed", &blind),
        ("feature.direction-frame-assumed", &blind),
        ("feature.profile-transition-region-assumed", &blind),
        ("feature.loft-end-condition-assumed", &loft),
        ("feature.loft-end-condition-assumed", &bare),
    ] {
        let detail = "Step f3d:model:feature#1 is worded anew.";
        let found = read(operation, &format!("f3d/{code}"), detail);
        assert!(found.is_some(), "{code}");
    }
    let own = "f3d/feature.face-recipe-own-name-assumed";
    let end = extrude("to_geometry");
    assert_eq!(read(&end, own, "An end is worded anew."), Some(FACE_END));
    let flange = json!({"kind": "sheet_metal", "value": {"kind": {"kind": "flange",
        "value": {"rule": "f3d:rule#1"}}}});
    let values = "f3d/feature.sheet-metal-rule-values-assumed";
    let rule = "Rule f3d:rule#1 is worded anew.";
    assert_eq!(read(&flange, values, rule), Some(BEND));
    // One side at the nearest place says nothing of the other.
    let word = "f3d/feature.extrude-target-word-assumed";
    let both = "Extrude f3d:model:feature#1 assumes that target word 1 of the first side selects the nearest place and target word 2 of the second side selects the farthest place where the profile meets the target (DR-329).";
    assert!(read(&blind, word, both).is_some());
}

#[test]
fn a_rail_sweep_written_as_before_and_uncompared_regions_change_nothing() {
    let sweep = json!({"kind": "sweep", "value": {}});
    let code = "f3d/feature.sweep-rail-turn-assumed";
    let detail = "feature f3d:model:feature#1: its section is assumed to keep the stated orientation, without a turn toward the guide rail.";
    assert_eq!(read(&sweep, code, detail), None);
    let oriented = Written {
        oriented: true,
        ..Written::default()
    };
    assert!(read_among(&sweep, code, detail, oriented).is_some());

    let regions = "f3d/feature.profile-transition-region-assumed";
    let shown = "Feature f3d:model:feature#1 takes its profile from the regions that its stored transition shows; ";
    let capped = format!(
        "{shown}the reading of its stored rings reached a work cap, so they are not compared."
    );
    assert_eq!(read(&extrude("amount"), regions, &capped), None);
    let open = format!("{shown}no stored ring contradicts them, and not every stored ring closes with its stored pieces.");
    assert_eq!(read(&extrude("amount"), regions, &open), Some(REGION));
}

/// The bends of the folded body show the radius of an assumed rule and never its K-factor.
#[test]
fn an_assumed_k_factor_is_told_from_the_values_a_folded_body_shows() {
    let flange = json!({"kind": "sheet_metal", "value": {"kind": {"kind": "flange",
        "value": {"rule": "f3d:rule#1"}}}});
    let design = design(&flange);
    let code = "f3d/feature.sheet-metal-rule-values-assumed";
    let assumed = |detail: &str| {
        let report = report(code, detail);
        let feature = json!({"id": "f3d:model:feature#1"});
        k_factor(&feature, &design, &Losses::of(report.losses()))
    };
    let all = |rule: &str| {
        format!("Each of the bend radius, the relief, corner and gap values and the K factor of version-0 sheet-metal rule {rule} is read from the place that version 1 gives it (DR-93).")
    };
    assert!(assumed(&all("f3d:rule#1")) && !assumed(&all("f3d:rule#2")));
    assert!(!assumed("The thickness, in a record version above 1, of sheet-metal rule f3d:rule#1 is read from the place that version 1 gives it (DR-93)."));
}

/// A step only looks at losses whose code can say something of it.
#[test]
fn losses_with_other_codes_are_left_out_at_once() {
    let mut report = report("f3d/feature.revolve-axis-sense-assumed", RECORD);
    for code in [
        "f3d/feature.other",
        "other/feature.revolve-axis-sense-assumed",
    ] {
        report.push_coded(Severity::Degraded, "source", code, RECORD);
    }
    report.push_coded(
        Severity::Degraded,
        "source",
        "f3d/scope.owner-position-assumed",
        RECORD,
    );
    assert_eq!(Losses::of(report.losses()).0.len(), 2);
}
