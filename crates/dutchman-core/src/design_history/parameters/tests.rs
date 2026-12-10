//! Synthetic wire records with an independently retained legacy baseline.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::ir_read::Fallback;
use serde_json::json;

fn parameter(id: &str, position: u32, owner: Option<&str>) -> Value {
    let mut row = json!({"id": id, "scope": "part", "position": position,
        "name": "width", "kind": {"kind": "quantity", "value": {"length":1,"mass":0,"angle":0,"time":0}},
        "unit": [{"symbol":"mm","power":1}],
        "definition": {"kind":"expression", "value":{"kind":"source", "dialect":{"kind":"fusion"},
            "tokens":[{"kind":"text","value":"size / 2"}], "unplaced":[]}},
        "value":{"kind":"number","value":7.0}});
    if let Some(owner) = owner {
        row["owner"] = json!({"kind":"feature","value":owner});
    }
    row
}
fn document(rows: Vec<Value>) -> ReadView {
    ReadView::from_test_document(json!({"model":{},"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[
            {"kind":"feature","value":"a"},{"kind":"feature","value":"b"}]}}],
        "features":[{"id":"a","name":"Edit"},{"id":"b","name":"Edit"}],
        "parameters":rows}}))
}
#[test]
fn driven_and_unset_keep_caches_without_inventing_expressions() {
    for definition in ["driven", "unset"] {
        let mut row = parameter("p", 0, None);
        row["definition"] = json!({"kind":definition});
        if definition == "unset" {
            row.as_object_mut().unwrap().remove("value");
        }
        let result = read(&document(vec![row]), "part");
        assert_eq!(result.source, Source::Design);
        assert_eq!(result.rows[0].entry.expression, "");
        assert_eq!(result.rows[0].entry.value.is_some(), definition == "driven");
    }
}
#[test]
fn duplicate_identity_and_position_are_refused() {
    for bad in [parameter("p", 1, None), parameter("q", 0, None)] {
        let result = read(&document(vec![parameter("p", 0, None), bad]), "part");
        assert_eq!(result.source, Source::Declined);
    }
}
#[test]
fn unknown_definitions_and_neutral_text_fall_back() {
    for definition in [
        json!({"kind":"assigned","value":"program"}),
        json!({"kind":"expression","value":{"kind":"neutral","value":{"text":"7 mm","refs":[],"measures":[]}}}),
    ] {
        let mut row = parameter("p", 0, None);
        row["definition"] = definition;
        assert_eq!(read(&document(vec![row]), "part").source, Source::Declined);
    }
}

#[test]
fn contents_and_the_scope_reader_read_the_same_synthetic_document() {
    use crate::design_history::tests as built;
    let scope = "test:design:product-definition#1";
    let row = json!({"id": "test:design:parameter#1", "scope": scope, "name": "width",
        "kind": {"kind": "quantity", "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}},
        "unit": [{"symbol": "mm", "power": 1}], "definition": {"kind": "driven"},
        "value": {"kind": "number", "value": 7.0}, "native_options": {}, "source_settings": {}});
    let ir = built::design_with_parameters(
        vec![built::feature(1, "Edit", built::native("synthetic"))],
        Vec::new(),
        None,
        vec![row],
    );
    let model = crate::Model {
        ir,
        fidelity: None,
        name: "Synthetic".into(),
        source_file: None,
        assembly: None,
        source_step: None,
        merge_bodies: false,
        openscad: None,
        configuration_geometry: Default::default(),
    };
    // The contents list reads the design through the same scope reader, so the entries agree.
    let baseline = crate::contents::parameters(&model);
    assert_eq!(baseline.len(), 1);
    let document = crate::ir_wire::to_value(&model.ir).unwrap();
    let view = ReadView::from_test_document(document);
    let result = read(&view, scope);
    assert_eq!(result.source, Source::Design);
    assert_eq!(
        result.rows.into_iter().map(|p| p.entry).collect::<Vec<_>>(),
        baseline
    );
}
fn document_with_parameter() -> Value {
    json!({"scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[
            {"kind":"feature","value":"a"}]}}],
        "features":[{"id":"a","name":"Edit"}],
        "parameters":[parameter("synthetic:model:parameter#1",0,None)]})
}

#[test]
fn cached_angle_uses_degrees_and_boolean_is_not_a_number() {
    let mut angle = parameter("p", 0, None);
    angle["kind"]["value"] = json!({"length":0,"mass":0,"angle":1,"time":0});
    angle["unit"] = json!([{"symbol":"rad","power":1}]);
    angle["value"]["value"] = json!(std::f64::consts::FRAC_PI_2);
    let result = read(&document(vec![angle]), "part");
    assert_eq!(result.source, Source::Design);
    assert_eq!(
        result.rows[0].entry.value,
        Some(ParameterAmount::Number(90.0))
    );
    assert_eq!(result.rows[0].entry.unit, Some("deg"));
    let mut flag = parameter("p", 0, None);
    flag["kind"] = json!({"kind":"boolean"});
    flag.as_object_mut().unwrap().remove("unit");
    flag["value"] = json!({"kind":"boolean","value":true});
    let result = read(&document(vec![flag]), "part");
    assert_eq!(result.source, Source::Design);
    assert_eq!(
        result.rows[0].entry.value,
        Some(ParameterAmount::Boolean(true))
    );
}

#[test]
fn excessive_records_and_expression_text_are_refused() {
    let rows = vec![parameter("p", 0, None); MAX_RECORDS + 1];
    assert_eq!(read(&document(rows), "part").source, Source::Declined);
    let mut row = parameter("p", 0, None);
    row["definition"]["value"]["tokens"][0]["value"] = json!("x".repeat(MAX_TEXT + 1));
    let result = read(&document(vec![row]), "part");
    assert!(
        matches!(result.fallback,Some(Fallback::Incomplete(ref reason)) if reason.contains("too long"))
    );
}
