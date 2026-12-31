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
    // The steps stand in no timeline, as in a slice.
    wire["fragment"] = json!(true);
    let mut ir: cadmpeg_ir::CadIr = crate::ir_wire::from_value(wire).unwrap();
    ir.fragment = false;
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
        ir: ir.into(),
        fidelity: None,
        name: "Synthetic".to_owned(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        preview: None,
        linked_copies: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

/// A slice with the steps `steps`.
fn part(steps: &[&str]) -> Model {
    let mut part = design(steps, &[]);
    part.ir.fragment = true;
    part
}

fn reported(rows: &[(&str, &str)]) -> Report {
    let mut report = Report::default();
    for (code, detail) in rows {
        report.push_coded(Severity::Degraded, *code, code, *detail);
    }
    report
}

/// The texts of the losses `rows` (code and text) that the part with `steps` gets.
fn got(design: &Model, rows: &[(&str, &str)], steps: &[&str]) -> Vec<String> {
    PartLosses::new(design, reported(rows).losses())
        .of(&part(steps))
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
        assert_eq!(got(&whole, &rows, &[id]), std::slice::from_ref(text));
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
        .of(&part(&[FIRST]))
        .is_empty());
    // Nor does such a part get a loss of the opened design.
    let mut other = part(&[FIRST]);
    other.source_file = Some("Bolt.f3d".to_owned());
    let named = format!("feature {FIRST}: assumed");
    let sorted = PartLosses::new(&whole, reported(&[(AMBIGUOUS, named.as_str())]).losses());
    assert!(sorted.of(&other).is_empty());
    assert_eq!(sorted.of(&part(&[FIRST])).len(), 1);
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
    assert_eq!(got(&whole, &rows, &[bolt]), std::slice::from_ref(&inserted));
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

/// A part with a body and no step, of the opened design or of the inserted design `key`.
fn bare(key: Option<&str>) -> Model {
    let mut part = part(&[]);
    let geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let mut rows = serde_json::to_value(&geometry).unwrap().to_string();
    if let Some(key) = key {
        rows = rows.replace("synthetic:cube:", &format!("f3d:{key}@cube:"));
    }
    part.ir.geometry = serde_json::from_str(&rows).unwrap();
    part
}

#[test]
fn a_timeline_that_did_not_decode_is_said_of_every_part_of_its_document_only() {
    let whole = design(&[BOLT], &[("bolt", "Bolt")]);
    let sorted = |rows: &[(&str, &str)]| PartLosses::new(&whole, reported(rows).losses());
    let own = sorted(&[(UNDECODED, "damaged")]);
    assert_eq!(own.of(&bare(None)).len(), 1);
    assert!(own.of(&part(&[BOLT])).is_empty());
    let inserted = sorted(&[(UNDECODED, "xref Bolt: damaged")]);
    assert!(inserted.of(&bare(None)).is_empty());
}

#[test]
fn inserted_designs_of_one_name_share_the_reason_their_timeline_did_not_decode() {
    let named = [("bolt", "Bolt"), ("pin", "Bolt"), ("nut", "Bolt")];
    let rows = [(UNDECODED, "xref Bolt: damaged")];
    let said = |whole: &Model, key: &str| -> Vec<String> {
        PartLosses::new(whole, reported(&rows).losses())
            .of(&bare(Some(key)))
            .into_iter()
            .map(|loss| loss.detail)
            .collect()
    };
    let whole = design(&[FIRST], &named);
    for key in ["bolt", "pin", "nut"] {
        assert_eq!(said(&whole, key), ["xref Bolt: damaged"]);
    }
    // One of them has steps, so the name alone doesn't say which the loss is about.
    let whole = design(&[FIRST, BOLT], &named);
    assert!(said(&whole, "bolt").is_empty());
    for key in ["pin", "nut"] {
        let texts = said(&whole, key);
        assert_eq!(texts.len(), 1);
        assert!(texts[0].contains("can't be told"), "{texts:?}");
    }
}

fn holding(parts: Vec<Model>) -> crate::Assembly {
    crate::Assembly {
        own_part: None,
        parts: parts.into(),
        definitions: Vec::new(),
        identities: Vec::new(),
        placements: Vec::new(),
        joints: Vec::new(),
        left_out: Vec::new(),
        held: Vec::new(),
        joint_notes: Vec::new(),
        stored_placements: Vec::new(),
    }
}

/// The holder is a slice itself, which can't say what else the design holds.
#[test]
fn the_parts_of_a_chosen_sub_assembly_keep_the_losses_that_name_no_step() {
    use crate::design_history::states::measures::DesignStates;
    let (own, other) = (
        "f3d:model:feature#52:Extrude2:950",
        "f3d:model:feature#52:Extrude1:900",
    );
    let mut holder = part(&[]);
    holder.assembly = Some(holding(vec![part(&[own]), bare(Some("bolt"))]));
    let mut whole = design(&[own, other], &[("bolt", "Bolt")]);
    whole.assembly = Some(holding(vec![holder, part(&[other])]));
    let said = "Extrude scope record 950 names an absent Sketch";
    let mut report = reported(&[
        (ABSENT, said),
        (ABSENT, "Extrude scope record 900 names an absent Sketch"),
        (ABSENT, "Profile sketch absent"),
        (UNDECODED, "xref Bolt: damaged"),
    ]);
    let chosen = crate::parts::select(&whole, 1, true).unwrap();
    report.choose_part(&whole, &chosen);
    let states = DesignStates::of_report(&chosen, &report);
    let texts = |part: &Model| -> Vec<String> {
        let losses = states.losses_of(part);
        losses.into_iter().map(|loss| loss.detail).collect()
    };
    let parts = &chosen.assembly.as_ref().unwrap().parts;
    assert_eq!(texts(&parts[0]), [said]);
    assert_eq!(texts(&parts[1]), ["xref Bolt: damaged"]);
    assert_eq!(report.history_losses().len(), 2);
    assert_eq!(report.losses().len(), 4);
}

#[test]
fn a_chosen_part_is_judged_by_its_own_losses_and_what_is_reported_later() {
    let mut whole = design(&[FIRST, SECOND], &[]);
    whole.assembly = Some(holding(vec![part(&[FIRST]), part(&[SECOND])]));
    let texts = [FIRST, SECOND].map(|id| format!("feature {id}: assumed"));
    let rows = [
        (AMBIGUOUS, texts[0].as_str()),
        (AMBIGUOUS, texts[1].as_str()),
        (ABSENT, "Profile sketch absent"),
    ];
    let mut report = reported(&rows);
    assert_eq!(report.history_losses().len(), 3);
    let chosen = crate::parts::select(&whole, 2, false).unwrap();
    report.choose_part(&whole, &chosen);
    report.push_coded(Severity::Info, "part", crate::HISTORY_CUT, "stops at 1");
    let judged: Vec<_> = report
        .history_losses()
        .iter()
        .map(|loss| loss.detail.clone())
        .collect();
    assert_eq!(judged, [texts[1].as_str(), "stops at 1"]);
    assert_eq!(report.losses().len(), 4);
}
