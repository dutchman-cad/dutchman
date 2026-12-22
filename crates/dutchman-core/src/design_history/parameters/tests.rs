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
fn baseline(_: Scope<'_>) -> Vec<Parameter> {
    vec![Parameter {
        id: "p".into(),
        owner: None,
        entry: ParameterEntry {
            name: "width".into(),
            value: Some(ParameterAmount::Number(7.0)),
            unit: Some("mm"),
            expression: "size / 2".into(),
            feature: None,
        },
    }]
}
#[test]
fn cached_value_and_source_expression_are_independent() {
    let view = document(vec![parameter("p", 0, None)]);
    let result = read(&view, "part", baseline);
    assert_eq!(result.source, Source::Design);
    assert_eq!(result.rows, baseline_for_test());
    assert_eq!(result.fallback, None);
}
fn baseline_for_test() -> Vec<Parameter> {
    document(vec![]).read("part", baseline).rows
}
#[test]
fn driven_and_unset_keep_caches_without_inventing_expressions() {
    for definition in ["driven", "unset"] {
        let mut row = parameter("p", 0, None);
        row["definition"] = json!({"kind":definition});
        if definition == "unset" {
            row.as_object_mut().unwrap().remove("value");
        }
        let result = read(&document(vec![row]), "part", baseline);
        assert_eq!(result.source, Source::Design);
        assert_eq!(result.rows[0].entry.expression, "");
        assert_eq!(result.rows[0].entry.value.is_some(), definition == "driven");
    }
}
#[test]
fn owner_and_name_collisions_bind_by_identity() {
    let result = read(
        &document(vec![
            parameter("q", 0, Some("b")),
            parameter("p", 0, None),
            parameter("r", 0, Some("a")),
        ]),
        "part",
        baseline,
    );
    assert_eq!(result.source, Source::Design);
    assert_eq!(
        result
            .rows
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["p", "r", "q"]
    );
    let (bound, negated) = dimension(&json!({"kind":"negated","value":"q"}), &result.rows).unwrap();
    assert!(negated);
    assert_eq!(bound.unwrap().owner.as_deref(), Some("b"));
    assert!(dimension(&json!({"kind":"parameter","value":"missing"}), &result.rows).is_err());
}
#[test]
fn unit_mismatch_discards_the_entire_prefix() {
    let mut bad = parameter("q", 1, None);
    bad["unit"] = json!([{"symbol":"deg","power":1}]);
    let result = read(
        &document(vec![parameter("p", 0, None), bad]),
        "part",
        baseline,
    );
    assert_eq!(result.rows, baseline_for_test());
    assert!(
        matches!(result.fallback,Some(Fallback::Incomplete(ref reason)) if reason.contains("unit does not match"))
    );
}
#[test]
fn incomplete_records_keep_named_reasons() {
    for field in ["name", "scope", "position", "definition", "kind"] {
        let mut bad = parameter("q", 1, None);
        bad.as_object_mut().unwrap().remove(field);
        let result = read(
            &document(vec![parameter("p", 0, None), bad]),
            "part",
            baseline,
        );
        assert_eq!(result.source, Source::Legacy, "{field}");
        assert_eq!(result.rows, baseline_for_test());
        assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
    }
}
#[test]
fn duplicate_identity_and_position_are_refused() {
    for bad in [parameter("p", 1, None), parameter("q", 0, None)] {
        let result = read(
            &document(vec![parameter("p", 0, None), bad]),
            "part",
            baseline,
        );
        assert_eq!(result.source, Source::Legacy);
    }
}
#[test]
fn another_scope_is_not_combined_with_this_one() {
    let mut other = parameter("q", 0, None);
    other["scope"] = json!("other");
    let result = read(
        &document(vec![other, parameter("p", 0, None)]),
        "part",
        baseline,
    );
    assert_eq!(result.source, Source::Design);
    assert_eq!(result.rows, baseline_for_test());
}
#[test]
fn unknown_definitions_and_neutral_text_fall_back() {
    for definition in [
        json!({"kind":"assigned","value":"program"}),
        json!({"kind":"expression","value":{"kind":"neutral","value":{"text":"7 mm","refs":[],"measures":[]}}}),
    ] {
        let mut row = parameter("p", 0, None);
        row["definition"] = definition;
        assert_eq!(
            read(&document(vec![row]), "part", baseline).source,
            Source::Legacy
        );
    }
}

#[test]
fn legacy_contents_and_design_read_the_same_synthetic_document() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    wire["model"]["parameters"] = json!([{
        "id":"synthetic:model:parameter#1", "ordinal":0, "name":"width",
        "expression":"size / 2", "value":{"kind":"length","value":7.0},
        "dependencies":[], "properties":{}
    }]);
    // Decode once, take the legacy baseline, and snapshot that same document.
    let ir = crate::ir_wire::from_str(&wire.to_string()).unwrap();
    let model = crate::Model {
        ir,
        fidelity: None,
        name: "Synthetic".into(),
        source_file: None,
        assembly: None,
        source_step: None,
        preview: None,
        merge_bodies: false,
        openscad: None,
        configuration_geometry: Default::default(),
    };
    let baseline = crate::contents::parameters(&model);
    let mut document = crate::ir_wire::to_value(&model.ir).unwrap();
    let fixture = document_with_parameter();
    document["design"] = fixture;
    let view = ReadView::from_test_document(document);
    let result = read(&view, "part", |_| Vec::new());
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
    let result = read(&document(vec![angle]), "part", baseline);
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
    let result = read(&document(vec![flag]), "part", baseline);
    assert_eq!(result.source, Source::Design);
    assert_eq!(
        result.rows[0].entry.value,
        Some(ParameterAmount::Boolean(true))
    );
}

#[test]
fn a_parameter_only_scope_needs_no_productive_timeline() {
    let mut wire = document_with_parameter();
    wire["containers"][0]["value"]["members"] = json!([]);
    wire["parameters"][0]["id"] = json!("p");
    let view = ReadView::from_test_document(json!({"design":wire}));
    let result = read(&view, "part", baseline);
    assert_eq!(result.source, Source::Design);
    assert_eq!(result.rows, baseline_for_test());
}

#[test]
fn excessive_records_and_expression_text_are_refused() {
    let rows = vec![parameter("p", 0, None); MAX_RECORDS + 1];
    assert_eq!(
        read(&document(rows), "part", baseline).source,
        Source::Legacy
    );
    let mut row = parameter("p", 0, None);
    row["definition"]["value"]["tokens"][0]["value"] = json!("x".repeat(MAX_TEXT + 1));
    let result = read(&document(vec![row]), "part", baseline);
    assert!(
        matches!(result.fallback,Some(Fallback::Incomplete(ref reason)) if reason.contains("too long"))
    );
}
