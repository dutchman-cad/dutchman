#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use dutchman_core::{Report, Severity};
use serde_json::json;

const RECORD: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#12";

fn read(operation: &Value, code: &str, detail: &str) -> Option<&'static str> {
    let design = json!({"features": [
        {"id": "f3d:model:feature#1", "native_ref": RECORD,
            "definition": {"operation": operation}},
        {"id": "f3d:model:feature#11", "definition": {"operation": operation}}]});
    let mut report = Report::default();
    report.push_coded(Severity::Degraded, "source", code, detail);
    let other = json!({"id": "f3d:model:feature#11"});
    let own = reading(
        &json!({"id": "f3d:model:feature#1"}),
        &design,
        report.losses(),
    );
    if detail.contains("feature#1 ") || detail.contains(RECORD) {
        assert_eq!(reading(&other, &design, report.losses()), None, "{code}");
    }
    own
}

fn extrude(end: &str) -> Value {
    json!({"kind": "extrude", "value": {"span": {"kind": "between",
        "start": {"kind": "at_origin"}, "end": {"kind": end, "value": {}}}}})
}

#[test]
fn every_loss_that_names_a_step_counts_for_that_step_alone() {
    for (code, what) in NAMED {
        for detail in [
            "Extrude f3d:model:feature#1 is read so.".to_owned(),
            format!("Loft scope {RECORD} has a scope type of version 7."),
        ] {
            let found = read(&extrude("amount"), &format!("f3d{code}"), &detail);
            assert_eq!(found, Some(what), "{code}");
        }
        let found = read(&extrude("amount"), &format!("f3d{code}"), "Another step.");
        assert_eq!(found, None, "{code}");
    }
    let detail = "feature f3d:model:feature#1: a note.";
    for code in [
        "f3d/feature.construction-name-composed",
        "f3d/feature.fillet-set-flag-assumed",
        "sldprt/feature.loft-merge-flag-assumed",
    ] {
        assert_eq!(read(&extrude("amount"), code, detail), None, "{code}");
    }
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
    let candidate = "f3d/feature.extrude-target-candidate-assumed";
    assert_eq!(
        read(&extrude("to_geometry"), candidate, end),
        Some(FACE_END)
    );

    let picked = |kind: &str, entity: &str| {
        json!({"kind": kind, "value": {"path": {"picks": {"kind": "named", "value": [{
            "target": {"kind": "native", "value": {}}, "native": {"codec": "f3d"},
            "resolved": [{"kind": entity, "value": "f3d:entity#1"}]}]}}}})
    };
    for (kind, entity, code, what) in [
        ("sweep", "edge", "history.edge-first-name-assumed", EDGE),
        (
            "sheet_metal",
            "edge",
            "history.edge-selection-updated-edge-assumed",
            EDGE,
        ),
        (
            "pattern",
            "body",
            "geometry.body-link-length-assumed",
            "which body it repeats",
        ),
    ] {
        let code = format!("f3d/{code}");
        let detail = "Operand f3d:operand#9 is read so.";
        assert_eq!(read(&picked(kind, entity), &code, detail), Some(what));
        assert_eq!(read(&picked(kind, "face"), &code, detail), None);
        assert_eq!(read(&picked("revolve", entity), &code, detail), None);
    }
    let rule = "f3d/feature.sheet-metal-rule-values-assumed";
    assert_eq!(
        read(&picked("sheet_metal", "edge"), rule, "A rule."),
        Some(BEND)
    );
}
