#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::{json, Value};

use super::*;
use crate::{Report, Severity};

const ABSENT: &str = "f3d/feature.extrude-profile-sketch-absent";
const AMBIGUOUS: &str = "f3d/history.fillet-edge-ambiguous";
const UNDECODED: &str = "f3d/design.intent-undecoded";

/// A design of empty geometry with the steps `steps`, and the inserted designs `inserted`, each
/// with its key and name.
fn design(steps: &[&str], inserted: &[(&str, &str)]) -> Model {
    let mut wire = crate::ir_wire::to_value(&cadmpeg_ir::CadIr::empty()).unwrap();
    let mut steps = steps.to_vec();
    steps.sort_unstable();
    wire["design"]["features"] = steps
        .iter()
        .map(|id| {
            json!({"id": id, "definition": {"operation": {"kind": "native", "value": {
                "kind": "test:operation", "native_options": {}, "source_settings": {}}}}})
        })
        .collect();
    let mut ir: cadmpeg_ir::CadIr = {
        // The steps stand in no timeline, as in a slice.
        wire["fragment"] = json!(true);
        crate::ir_wire::from_value(wire).unwrap()
    };
    ir.model.product_definitions = inserted
        .iter()
        .map(|(key, name)| {
            let row: Value = json!({"id": format!("f3d:xref:product-definition#{key}"),
                "label": name, "storage": {"kind": "embedded"}, "bom_properties": {},
                "bodies": [], "occurrences": [], "instance_bodies": []});
            serde_json::from_value(row).unwrap()
        })
        .collect();
    Model {
        ir,
        fidelity: None,
        name: "Synthetic".to_owned(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

/// The texts of the losses `rows` (code and text) that the part with `steps` gets.
fn got(design: &Model, rows: &[(&str, &str)], steps: &[&str]) -> Vec<String> {
    let mut report = Report::default();
    for (code, detail) in rows {
        report.push_coded(Severity::Degraded, *code, code, *detail);
    }
    PartLosses::new(design, report.losses())
        .of(&self::design(steps, &[]))
        .into_iter()
        .map(|loss| loss.detail)
        .collect()
}

const FIRST: &str = "f3d:model:feature#Fillet1:7";
const SECOND: &str = "f3d:model:feature#Fillet2:8";
const BOLT: &str = "f3d:bolt@model:feature#Fillet1:7";
const PIN: &str = "f3d:pin@model:feature#Fillet1:7";

#[test]
fn a_loss_belongs_to_the_part_that_holds_the_step_it_names() {
    // Two inserted designs of one name, one of them inside another inserted design.
    let whole = design(
        &[FIRST, SECOND, BOLT, PIN],
        &[("bolt", "Bolt"), ("pin", "Bolt")],
    );
    let texts = [FIRST, SECOND, BOLT, PIN].map(|id| {
        let from = if id.contains('@') { "xref Bolt: " } else { "" };
        format!("{from}Fillet group 0 of feature {id}: the edge at slot 3")
    });
    let rows: Vec<(&str, &str)> = texts
        .iter()
        .map(|text| (AMBIGUOUS, text.as_str()))
        .collect();
    for (id, text) in [FIRST, SECOND, BOLT, PIN].into_iter().zip(&texts) {
        assert_eq!(got(&whole, &rows, &[id]), [text.clone()]);
    }
    assert_eq!(got(&whole, &rows, &[FIRST, SECOND]), texts[..2]);
}

#[test]
fn a_loss_of_a_file_read_on_its_own_is_no_loss_of_a_step_with_the_same_id() {
    let mut own = Report::default();
    let text = format!("Fillet group 0 of feature {FIRST}: the edge at slot 3");
    own.push_coded(Severity::Degraded, AMBIGUOUS, AMBIGUOUS, text);
    let mut report = Report::default();
    report.append_prefixed(own, "Bolt.f3d");
    let whole = design(&[FIRST], &[]);
    assert!(PartLosses::new(&whole, report.losses())
        .of(&whole)
        .is_empty());
}

#[test]
fn a_scope_record_names_one_extrude_of_its_own_document() {
    let (own, bolt) = (
        "f3d:model:feature#52:Extrude2:950",
        "f3d:bolt@model:feature#52:Extrude1:950",
    );
    let other = "f3d:model:feature#52:Extrude1:900";
    let whole = design(&[own, other, bolt], &[("bolt", "Bolt: M4")]);
    let said = "Extrude scope record 950 names an absent Sketch";
    let inserted = format!("xref Bolt: M4: {said}");
    let rows = [(ABSENT, said), (ABSENT, inserted.as_str())];
    assert_eq!(got(&whole, &rows, &[own]), [said]);
    assert_eq!(got(&whole, &rows, &[bolt]), [inserted.clone()]);
    assert!(got(&whole, &rows, &[other]).is_empty());
    // Two steps of the document have that record number.
    let twice = "f3d:model:feature#53:Extrude1:950";
    let whole = design(&[own, twice], &[]);
    assert!(got(&whole, &rows, &[own, twice]).is_empty());
}

#[test]
fn a_loss_that_names_no_step_goes_only_where_it_can_be_about_nothing_else() {
    let rows = [(ABSENT, "Profile sketch absent"), (UNDECODED, "damaged")];
    // One part holds every step of the document.
    let whole = design(&[FIRST, SECOND, BOLT], &[("bolt", "Bolt")]);
    assert_eq!(
        got(&whole, &rows, &[FIRST, SECOND]),
        ["Profile sketch absent"]
    );
    assert!(got(&whole, &rows, &[FIRST]).is_empty());
    assert!(got(&whole, &rows, &[BOLT]).is_empty());
    // Two inserted designs of one name can't be told apart by it.
    let named = [(ABSENT, "xref Bolt: Profile sketch absent")];
    assert_eq!(got(&whole, &named, &[BOLT]).len(), 1);
    let whole = design(&[BOLT, PIN], &[("bolt", "Bolt"), ("pin", "Bolt")]);
    assert!(got(&whole, &named, &[BOLT]).is_empty());
}

#[test]
fn a_timeline_that_did_not_decode_is_said_of_every_part_of_its_document_only() {
    let whole = design(&[BOLT], &[("bolt", "Bolt")]);
    let rows = [(UNDECODED, "damaged")];
    let sorted = |rows: &[(&str, &str)]| {
        let mut report = Report::default();
        for (code, detail) in rows {
            report.push_coded(Severity::Degraded, *code, code, *detail);
        }
        PartLosses::new(&whole, report.losses())
    };
    // A part of the opened design has a body and no step.
    let mut bare = design(&[], &[]);
    bare.ir.geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    assert_eq!(sorted(&rows).of(&bare).len(), 1);
    assert!(sorted(&rows).of(&design(&[BOLT], &[])).is_empty());
    assert!(sorted(&[(UNDECODED, "xref Bolt: damaged")])
        .of(&bare)
        .is_empty());
}
