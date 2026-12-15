//! Synthetic sheets and independently retained legacy rows on one document.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::contents::{ParameterAmount, ParameterEntry};
use crate::ir_read::Fallback;
use serde_json::json;

const SHEET: &str = "synthetic:test:spreadsheet#sheet";
const FEATURE: &str = "synthetic:test:feature#sheet";
const PARAMETER: &str = "synthetic:test:parameter#size";

fn document() -> Value {
    let legacy = json!({"id":SHEET,"feature":FEATURE,
        "cells":[{"address":"B2","parameter":PARAMETER}],
        "column_widths":[{"name":"B","pixels":80}],"row_heights":[],
        "merged_ranges":[],"native_ref":"sheet-record"});
    let mut sheet = legacy.clone();
    sheet.as_object_mut().unwrap().remove("feature");
    json!({"model":{"spreadsheets":[legacy]},"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[
            {"kind":"feature","value":FEATURE}]}}],
        "features":[{"id":FEATURE,"name":"Sheet","definition":{
            "operation":{"kind":"spreadsheet","value":SHEET}}}],
        "spreadsheets":[sheet],"parameters":[{
            "id":PARAMETER,"scope":"part","position":0,"name":"size",
            "owner":{"kind":"feature","value":FEATURE},"kind":{"kind":"integer"},
            "definition":{"kind":"expression","value":{"kind":"source",
                "dialect":{"kind":"fusion"},"tokens":[{"kind":"text","value":"7"}],"unplaced":[]}},
            "value":{"kind":"integer","value":7}}]}})
}
fn baseline(scope: Scope<'_>) -> Vec<Sheet> {
    scope
        .model
        .rows("spreadsheets")
        .iter()
        .map(|sheet| Sheet {
            sheet: serde_json::from_value(sheet.clone()).unwrap(),
            parameters: vec![Parameter {
                id: PARAMETER.into(),
                owner: Some(FEATURE.into()),
                entry: ParameterEntry {
                    name: "size".into(),
                    value: Some(ParameterAmount::Integer(7)),
                    unit: None,
                    expression: "7".into(),
                    feature: Some("Sheet".into()),
                },
            }],
        })
        .collect()
}
#[test]
fn spreadsheet_rows_match_legacy_without_double_counting() {
    let view = ReadView::from_test_document(document());
    let legacy = view.read("part", baseline);
    let design = read(&view, "part", baseline);
    assert_eq!(design.source, Source::Design);
    assert_eq!(design.rows, legacy.rows);
    assert_eq!(design.fallback, None);
}
#[test]
fn design_only_sheet_cells_aliases_and_references_roundtrip() {
    let mut wire = document();
    wire["model"] = json!({});
    let view = ReadView::from_test_document(serde_json::from_str(&wire.to_string()).unwrap());
    let result = read(&view, "part", baseline);
    assert_eq!(result.source, Source::Design);
    let row = &result.rows[0];
    assert_eq!(row.sheet.cells()[0].address.a1(), "B2");
    assert_eq!(
        row.sheet.cells()[0].parameter.as_str(),
        row.parameters[0].id
    );
    assert_eq!(row.parameters[0].entry.name, "size");
    let encoded = serde_json::to_value(&row.sheet).unwrap();
    let decoded: Spreadsheet = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, row.sheet);
}
#[test]
fn missing_and_ambiguous_ownership_discard_the_complete_scope() {
    for case in 0..4 {
        let mut wire = document();
        match case {
            0 => wire["design"]["features"][0]["definition"]["operation"]["kind"] = json!("native"),
            1 => {
                let duplicate = wire["design"]["features"][0].clone();
                wire["design"]["features"]
                    .as_array_mut()
                    .unwrap()
                    .push(duplicate);
            }
            2 => wire["design"]["parameters"][0]["owner"]["value"] = json!("other"),
            _ => wire["design"]["spreadsheets"][0]["cells"][0]["parameter"] = json!("missing"),
        }
        let view = ReadView::from_test_document(wire);
        let result = read(&view, "part", baseline);
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, view.read("part", baseline).rows);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
    }
}
#[test]
fn duplicate_sheets_aliases_and_count_bounds_fall_back() {
    for case in 0..3 {
        let mut wire = document();
        match case {
            0 => {
                let duplicate = wire["design"]["spreadsheets"][0].clone();
                wire["design"]["spreadsheets"]
                    .as_array_mut()
                    .unwrap()
                    .push(duplicate);
            }
            1 => {
                wire["design"]["spreadsheets"][0]["cells"] = json!([
                {"address":"B2","parameter":PARAMETER},{"address":"C2","parameter":PARAMETER}])
            }
            _ => {
                wire["design"]["spreadsheets"][0]["merged_ranges"] =
                    json!(vec![json!({}); MAX_MERGES + 1])
            }
        }
        let result = read(&ReadView::from_test_document(wire), "part", baseline);
        assert_eq!(result.source, Source::Legacy);
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
    }
}
#[test]
fn spreadsheet_read_retains_contents_and_history_rows() {
    let wire = document();
    let view = ReadView::from_test_document(wire.clone());
    let before = super::super::parameters::read(&view, "part", |_| Vec::new());
    let timeline = super::super::timeline::scoped::read(&view, "part", |_| Vec::new());
    assert_eq!(read(&view, "part", baseline).source, Source::Design);
    assert_eq!(
        super::super::parameters::read(&view, "part", |_| Vec::new()),
        before
    );
    assert_eq!(
        super::super::timeline::scoped::read(&view, "part", |_| Vec::new()),
        timeline
    );
    // No body is fabricated by a sheet-only scope, and snapshot reads do not
    // mutate either arena used by contents or reproduction serialization.
    assert!(view.geometry().rows("bodies").is_empty());
    assert_eq!(
        view.model().rows("spreadsheets"),
        wire["model"]["spreadsheets"].as_array().unwrap()
    );
    assert_eq!(
        view.design().rows("spreadsheets"),
        wire["design"]["spreadsheets"].as_array().unwrap()
    );
}

#[test]
fn spreadsheet_wire_and_reproduction_selection_retain_layout() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let wire = document();
    ir.model.spreadsheets =
        vec![serde_json::from_value(wire["model"]["spreadsheets"][0].clone()).unwrap()];
    let design_sheet: cadmpeg_ir::design::spreadsheet::Spreadsheet =
        serde_json::from_value(wire["design"]["spreadsheets"][0].clone()).unwrap();
    ir.design.spreadsheets = vec![design_sheet];
    let retained_model = crate::ir_retain::model(&ir.model, &|_| true).unwrap();
    let retained_design = crate::ir_retain::design(&ir.design, &|_| true);
    assert_eq!(retained_model.spreadsheets, ir.model.spreadsheets);
    assert_eq!(retained_design.spreadsheets, ir.design.spreadsheets);
    let again = crate::ir_wire::from_value(crate::ir_wire::to_value(&ir).unwrap()).unwrap();
    assert_eq!(again.model.spreadsheets, ir.model.spreadsheets);
    assert_eq!(again.design.spreadsheets, ir.design.spreadsheets);
}
