//! Synthetic wire records with an independently retained legacy baseline.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::ir_read::Fallback;
use serde_json::json;

fn parameter(id: &str, position: u32, owner: Option<&str>) -> Value {
    let mut row = json!({"id": id, "scope": "part", "position": position,
        "name": "width", "kind": {"kind": "quantity", "value": {"length":1,"mass":0,"angle":0,"time":0}},
        "unit": [{"symbol":"mm","power":1}],
        "definition": {"kind":"expression", "value":{"kind":"source", "value":{
            "dialect":{"kind":"fusion"},
            "tokens":[{"kind":"text","value":"size / 2"}], "unplaced":[]}}},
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
fn an_assigned_definition_is_declined_and_neutral_text_is_read() {
    let mut row = parameter("p", 0, None);
    row["definition"] = json!({"kind":"assigned","value":"program"});
    assert_eq!(read(&document(vec![row]), "part").source, Source::Declined);
    let mut row = parameter("p", 0, None);
    row["definition"] = json!({"kind":"expression","value":{"kind":"neutral","value":{"text":"7 mm","refs":[],"measures":[]}}});
    let result = read(&document(vec![row]), "part");
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows[0].entry.expression, "7 mm");
    // A neutral expression that measures the geometry has no text of its own.
    let mut row = parameter("p", 0, None);
    row["definition"] = json!({"kind":"expression","value":{"kind":"neutral","value":{"text":"@0","refs":[],"measures":[{}]}}});
    assert_eq!(read(&document(vec![row]), "part").source, Source::Declined);
}

#[test]
fn the_design_reads_as_the_parameters_listing() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut document = crate::ir_wire::to_value(&ir).unwrap();
    document["design"] = document_with_parameter();
    let view = ReadView::from_test_document(document);
    let result = read(&view, "part");
    assert_eq!(result.source, Source::Design);
    assert_eq!(
        result.rows.into_iter().map(|p| p.entry).collect::<Vec<_>>(),
        [ParameterEntry {
            name: "width".into(),
            value: Some(ParameterAmount::Number(7.0)),
            unit: Some("mm"),
            expression: "size / 2".into(),
            feature: None,
        }]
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
    row["definition"]["value"]["value"]["tokens"][0]["value"] = json!("x".repeat(MAX_TEXT + 1));
    let result = read(&document(vec![row]), "part");
    assert!(
        matches!(result.fallback,Some(Fallback::Incomplete(ref reason)) if reason.contains("too long"))
    );
}

fn sheet_document(parameters: Vec<Value>, cells: Vec<Value>) -> ReadView {
    ReadView::from_test_document(json!({"model":{},"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","name":"Body","members":[
            {"kind":"feature","value":"a"},{"kind":"feature","value":"b"}]}}],
        "features":[{"id":"a","name":"Sheet"},{"id":"b","name":"Pad"}],
        "parameters":parameters,
        "spreadsheets":[{"id":"s","cells":cells,"column_widths":[],"row_heights":[],"merged_ranges":[]}]}}))
}

#[test]
fn a_cell_without_an_alias_is_named_by_its_address_not_refused() {
    let mut cell = parameter("p", 0, Some("a"));
    cell.as_object_mut().unwrap().remove("name");
    let result = read(
        &sheet_document(vec![cell], vec![json!({"address":"B2","parameter":"p"})]),
        "part",
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows[0].cell.as_deref(), Some("B2"));
    assert_eq!(result.rows[0].entry.name, "");
    assert_eq!(result.rows[0].entry.feature.as_deref(), Some("Sheet"));
    // A parameter that is no cell has no other name to fall back on.
    let mut loose = parameter("p", 0, Some("a"));
    loose.as_object_mut().unwrap().remove("name");
    assert_eq!(
        read(&sheet_document(vec![loose], vec![]), "part").source,
        Source::Declined
    );
}

#[test]
fn a_cell_is_held_by_one_sheet_only() {
    let result = read(
        &sheet_document(
            vec![parameter("p", 0, Some("a"))],
            vec![
                json!({"address":"A1","parameter":"p"}),
                json!({"address":"A2","parameter":"p"}),
            ],
        ),
        "part",
    );
    assert_eq!(result.source, Source::Declined);
}

#[test]
fn parameters_a_source_lists_in_several_lists_keep_a_stable_order() {
    let mut second = parameter("q", 0, Some("a"));
    second.as_object_mut().unwrap().remove("position");
    let mut first = parameter("p", 0, Some("a"));
    first.as_object_mut().unwrap().remove("position");
    let result = read(&sheet_document(vec![second, first], vec![]), "part");
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    let ids: Vec<_> = result.rows.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["p", "q"]);
}

#[test]
fn a_parameter_a_container_owns_is_read_after_the_features_with_the_container_name() {
    let mut owned = parameter("c", 0, None);
    owned["owner"] = json!({"kind":"container","value":"root"});
    let result = read(
        &sheet_document(
            vec![owned, parameter("f", 0, Some("b")), parameter("u", 0, None)],
            vec![],
        ),
        "part",
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    let ids: Vec<_> = result.rows.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["u", "f", "c"]);
    assert_eq!(result.rows[2].owner.as_deref(), Some("root"));
    assert_eq!(result.rows[2].entry.feature.as_deref(), Some("Body"));
}

fn configured(overrides: Value) -> ReadView {
    ReadView::from_test_document(json!({"model":{},"design":{
        "scopes":[{"definition":"part","roots":["root"],"active_configuration":"c"}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[
            {"kind":"feature","value":"a"}]}}],
        "features":[{"id":"a","name":"Edit"}],
        "configurations":[{"id":"c","scope":"part","overrides":overrides,"active_arrangements":[]}],
        "parameters":[parameter("p", 0, None)]}}))
}

#[test]
fn the_active_configuration_is_the_base_unless_it_states_values_of_its_own() {
    let none = json!({"parameters":[],"features":[],"occurrences":[],"definitions":[]});
    let result = read(&configured(none), "part");
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    let own = json!({"parameters":[["p",{"value":{"kind":"number","value":1.0}}]],
        "features":[],"occurrences":[],"definitions":[]});
    let result = read(&configured(own), "part");
    assert_eq!(result.source, Source::Declined);
    assert!(
        matches!(result.fallback, Some(Fallback::Incomplete(ref why)) if why.contains("parameter values")),
        "{:?}",
        result.fallback
    );
}

fn referring(tokens: Value, from: Option<&str>) -> Value {
    let mut row = parameter("q", 1, from);
    row["definition"]["value"]["value"]["tokens"] = tokens;
    row
}

fn reference_to(id: &str) -> Value {
    json!({"kind":"reference","value":{"target":{"kind":"parameter","value":id}}})
}

#[test]
fn a_reference_is_spelled_by_the_name_of_its_parameter() {
    let mut width = parameter("p", 0, None);
    width["name"] = json!("width");
    let tokens = json!([reference_to("p"), {"kind":"text","value":" / 2"}]);
    let result = read(
        &sheet_document(vec![width, referring(tokens, None)], vec![]),
        "part",
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows[1].entry.expression, "width / 2");
    assert_eq!(result.rows[1].dependencies, ["p"]);
}

#[test]
fn a_reference_to_another_owners_parameter_is_qualified_by_that_owner() {
    let mut width = parameter("p", 0, Some("a"));
    width["name"] = json!("width");
    let tokens = json!([reference_to("p"), {"kind":"text","value":" * 2"}]);
    // From the same owner the name stands alone; from another it is qualified.
    let mut near = referring(tokens.clone(), Some("a"));
    near["id"] = json!("near");
    near["position"] = json!(1);
    let mut far = referring(tokens, Some("b"));
    far["id"] = json!("far");
    let result = read(&sheet_document(vec![width, near, far], vec![]), "part");
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    let by_id = |id: &str| result.rows.iter().find(|row| row.id == id).unwrap();
    assert_eq!(by_id("near").entry.expression, "width * 2");
    assert_eq!(by_id("far").entry.expression, "Sheet.width * 2");
}

#[test]
fn an_unaliased_cell_is_referred_to_by_its_address() {
    let mut cell = parameter("p", 0, Some("a"));
    cell.as_object_mut().unwrap().remove("name");
    let tokens = json!([reference_to("p"), {"kind":"text","value":" + 1"}]);
    let result = read(
        &sheet_document(
            vec![cell, referring(tokens, Some("b"))],
            vec![json!({"address":"B2","parameter":"p"})],
        ),
        "part",
    );
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows[1].entry.expression, "Sheet.B2 + 1");
}

#[test]
fn a_reference_the_design_does_not_state_declines_the_scope() {
    let result = read(
        &sheet_document(vec![referring(json!([reference_to("gone")]), None)], vec![]),
        "part",
    );
    assert_eq!(result.source, Source::Declined);
    let through = json!([{"kind":"reference","value":{"target":{"kind":"parameter","value":"q"},"through":{"path":[]}}}]);
    let result = read(
        &sheet_document(vec![referring(through, None)], vec![]),
        "part",
    );
    assert_eq!(result.source, Source::Declined);
}

#[test]
fn fusion_member_stream_keys_resolve_without_crossing_members() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let members = [
        ("11111111-1111-4111-8111-111111111111.f3d", 4.0),
        ("22222222-2222-4222-8222-222222222222.f3d", 8.0),
    ];
    let id = |member: &str, embedded: bool, encoded: bool, record: u32| {
        let namespace = if embedded {
            "model".to_owned()
        } else {
            format!("{member}@model")
        };
        let colon = if encoded { "%3A" } else { ":" };
        let stream = if embedded {
            format!("f3d{colon}{member}@{stream}")
        } else {
            format!("f3d{colon}{stream}")
        };
        format!(
            "f3d:{namespace}:parameter#{}:{stream}{record}",
            stream.len()
        )
    };
    for table_embedded in [false, true] {
        let rows: Vec<_> = members
            .iter()
            .map(|(member, value)| {
                let mut row = parameter(&id(member, table_embedded, false, 242), 0, None);
                row["value"]["value"] = json!(value);
                row
            })
            .collect();
        let design = json!({"parameters": rows});
        for (member, value) in members {
            let reference = id(member, !table_embedded, true, 242);
            let dimension = json!({"kind":"parameter", "value":reference});
            assert_eq!(bound(&design, &dimension).unwrap().unwrap().value, value);
            let missing = id(member, !table_embedded, true, 336);
            assert_eq!(
                bound(&design, &json!({"kind":"parameter","value":missing})),
                Err(format!("dimension parameter {missing} is missing"))
            );
        }
        let missing = id("absent.f3d", false, true, 242);
        assert_eq!(
            bound(&design, &json!({"kind":"parameter","value":missing})),
            Err(format!("dimension parameter {missing} is missing"))
        );
    }
}

#[test]
fn fusion_member_dimensions_bind_unprefixed_stream_table_keys() {
    let members = [
        ("11111111-1111-4111-8111-111111111111.f3d", 4.0),
        ("22222222-2222-4222-8222-222222222222.f3d", 8.0),
    ];
    for asset in ["FusionAssetName", "FusionAssetName_2"] {
        let stream = format!("{asset}[Active]/Design1/BulkStream.dat");
        let table_id = |member: &str, record| {
            format!(
                "f3d:{member}@model:parameter#{}:{stream}{record}",
                stream.len()
            )
        };
        let reference = |member: &str, record| {
            let encoded = format!("f3d%3A{stream}");
            format!(
                "f3d:{member}@model:parameter#{}:{encoded}{record}",
                encoded.len()
            )
        };
        let rows: Vec<_> = members
            .iter()
            .map(|(member, value)| {
                let mut row = parameter(&table_id(member, 17), 0, None);
                row["value"]["value"] = json!(value);
                row
            })
            .collect();
        let design = json!({"parameters":rows});
        for (member, value) in members {
            let key = reference(member, 17);
            eprintln!("dimension lookup: {key}");
            for row in crate::design_history::json::rows(&design, "parameters") {
                eprintln!("parameter table key: {}", row["id"]);
            }
            assert_eq!(
                bound(&design, &json!({"kind":"parameter","value":key}))
                    .unwrap()
                    .unwrap()
                    .value,
                value
            );
            let missing = reference(member, 18);
            assert_eq!(
                bound(&design, &json!({"kind":"parameter","value":missing})),
                Err(format!("dimension parameter {missing} is missing"))
            );
        }
        let missing = reference("absent.f3d", 17);
        assert_eq!(
            bound(&design, &json!({"kind":"parameter","value":missing})),
            Err(format!("dimension parameter {missing} is missing"))
        );
    }
}

#[test]
fn fusion_dimension_matches_retained_native_parameter_record() {
    use cadmpeg_ir::design::{dimension::Dimension, ids::ParameterId, parameter::DesignParameter};

    // 52 bytes of encoded stream, then record 707: the final 7 in a
    // feature's ID is its own record number, not part of the stream name.
    let lookup =
        "f3d:left@model:parameter#52:f3d%3AFusionAssetName[Active]/Design1/BulkStream.dat707";
    let canonical = fusion_parameter_key(lookup).unwrap();
    assert_eq!(
        canonical,
        (
            "left".into(),
            "FusionAssetName[Active]/Design1/BulkStream.dat".into(),
            707
        )
    );
    let dimension = Dimension::<f64>::Parameter(ParameterId::mint(lookup).unwrap());
    let dimension = serde_json::to_value(dimension).unwrap();
    let make_row = |member: &str, id: &str| {
        let mut row = parameter(id, 0, None);
        row["scope"] = json!("f3d:root:product-definition#1");
        row["native_ref"] = json!(format!(
            "f3d:{member}@FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter#707"
        ));
        row["native_options"] = json!({});
        row["source_settings"] = json!({});
        let typed: DesignParameter = serde_json::from_value(row).unwrap();
        serde_json::to_value(typed).unwrap()
    };
    let row = make_row("left", "f3d:left@model:parameter#retained");
    eprintln!(
        "dimension lookup: {}\nparameter table: {}\nnative record: {}",
        dimension["value"], row["id"], row["native_ref"]
    );
    assert_eq!(fusion_native_parameter_key(&row), Some(canonical));
    let design = json!({"parameters": [row.clone(), make_row("right", "f3d:right@model:parameter#retained")]});
    assert_eq!(bound(&design, &dimension).unwrap().unwrap().value, 7.0);
    let other = json!({"parameters": [make_row("right", "f3d:right@model:parameter#retained")]});
    assert!(bound(&other, &dimension)
        .unwrap_err()
        .ends_with("is missing"));
    assert!(
        bound(&json!({"parameters": [row.clone(), row]}), &dimension)
            .unwrap_err()
            .ends_with("is ambiguous")
    );
    // The canonical producer spelling already works without any fallback.
    let exact = make_row("left", lookup);
    assert_eq!(
        bound(&json!({"parameters": [exact]}), &dimension)
            .unwrap()
            .unwrap()
            .value,
        7.0
    );
}
