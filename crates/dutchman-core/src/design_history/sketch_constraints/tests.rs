//! Synthetic, independently specified legacy rows; no native file data.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::ir_read::Fallback;

fn operand(id: &str) -> Value {
    json!({"kind":"entity","value":id})
}
fn document(relations: Vec<Value>, definitions: Vec<Value>) -> Value {
    let design_rows: Vec<_> = relations
        .into_iter()
        .enumerate()
        .map(|(i, relation)| {
            json!({
        "id":format!("c{i}"),"sketch":"s","name":format!("Relation {i}"),"relation":relation,
        "native_options":{},"source_settings":{}})
        })
        .collect();
    let legacy_rows: Vec<_> = definitions
        .into_iter()
        .enumerate()
        .map(|(i, definition)| {
            json!({
        "id":format!("c{i}"),"sketch":"s","name":format!("Relation {i}"),"definition":definition})
        })
        .collect();
    json!({"model":{"sketch_constraints":legacy_rows},"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"f"}],"rollback":{"kind":"end"}}}],
        "features":[{"id":"f"}],
        "sketches":[{"id":"s","owner":"f","plane":{"kind":"placed","resolved":{
            "origin":[0,0,0],"x_axis":[1,0,0],"z_axis":[0,0,1]}}}],
        "sketch_entities":[
            {"id":"a","sketch":"s","construction":false,"roles":[],"definition":{"kind":"free","value":{"kind":"line","value":{"start":{"u":0,"v":0},"end":{"u":4,"v":0}}}}},
            {"id":"b","sketch":"s","construction":false,"roles":[],"definition":{"kind":"free","value":{"kind":"line","value":{"start":{"u":0,"v":2},"end":{"u":4,"v":2}}}}},
            {"id":"p","sketch":"s","construction":false,"roles":[],"definition":{"kind":"free","value":{"kind":"point","value":{"u":2,"v":0}}}}
        ],"sketch_constraints":design_rows}})
}
fn baseline(scope: Scope<'_>) -> Vec<Constraints> {
    vec![Constraints {
        owner: "f".into(),
        sketch: "s".into(),
        rows: scope.model.rows("sketch_constraints").to_vec(),
        parameters: vec![],
    }]
}
fn parity(relations: Vec<Value>, definitions: Vec<Value>) {
    let doc = document(relations, definitions);
    let view = ReadView::from_test_document(doc.clone());
    let expected = baseline_for(&view);
    let result = read(&view, "part", baseline);
    assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
    assert_eq!(result.rows, expected);
    assert_eq!(result.fallback, None);
    let mut only = doc;
    only.as_object_mut().unwrap().remove("model");
    let only = ReadView::from_test_document(only);
    assert_eq!(
        read(&only, "part", |_| panic!("design-only must be complete")).rows,
        expected
    );
    assert_eq!(
        baseline_for(&view),
        expected,
        "reading must not mutate either layer"
    );
}
fn baseline_for(view: &ReadView) -> Vec<Constraints> {
    view.read("part", baseline).rows
}
#[test]
fn pair_families_keep_identity_names_and_order() {
    let mut relations = vec![];
    let mut definitions = vec![];
    for family in [
        "concentric",
        "collinear",
        "parallel",
        "perpendicular",
        "tangent",
        "curvature",
    ] {
        relations.push(json!({"kind":family,"value":{"a":operand("b"),"b":operand("a")}}));
        definitions.push(json!({"kind":family,"first":"b","second":"a"}));
    }
    parity(relations, definitions);
}
#[test]
fn single_entity_families() {
    for family in ["horizontal", "vertical", "fixed"] {
        let key = if family == "fixed" { "of" } else { "a" };
        parity(
            vec![json!({"kind":family,"value":{key:operand("a")}})],
            vec![json!({"kind":family,"entity":"a"})],
        );
    }
}
#[test]
fn point_relations_and_equal() {
    parity(
        vec![
            json!({"kind":"coincident","value":{"a":operand("p"),"b":operand("a")}}),
            json!({"kind":"midpoint","value":{"point":"p","of":operand("a")}}),
            json!({"kind":"symmetric","value":{"a":operand("p"),"b":operand("p"),"about":operand("a")}}),
            json!({"kind":"symmetric","value":{"a":operand("p"),"b":operand("p"),"about":operand("p")}}),
            json!({"kind":"equal","value":{"members":[operand("a"),operand("b")]}}),
        ],
        vec![
            json!({"kind":"coincident","entities":["p","a"]}),
            json!({"kind":"midpoint","point":operand("p"),"entity":"a"}),
            json!({"kind":"symmetric","first":operand("p"),"second":operand("p"),"axis":"a"}),
            json!({"kind":"point_symmetric","first":operand("p"),"second":operand("p"),"center":operand("p")}),
            json!({"kind":"equal","first":"a","second":"b"}),
        ],
    );
}
#[test]
fn literal_dimensions_decline_without_manufacturing_parameters() {
    for family in ["radial", "distance", "angle"] {
        let body = match family {
            "radial" => json!({"of":"a","measure":"radius","value":{"kind":"literal","value":3.0}}),
            "distance" => {
                json!({"a":operand("a"),"b":operand("b"),"value":{"kind":"literal","value":2.0}})
            }
            _ => {
                json!({"between":{"kind":"between","value":[operand("a"),operand("b")]},"value":{"kind":"literal","value":1.0}})
            }
        };
        refuses(
            document(vec![json!({"kind":family,"value":body})], vec![]),
            "literal constraint dimensions",
        );
    }
}
#[test]
fn parameter_expression_is_retained_by_identity() {
    let mut doc = document(
        vec![
            json!({"kind":"radial","value":{"of":"a","measure":"radius","value":{"kind":"parameter","value":"size"}}}),
        ],
        vec![json!({"kind":"radius","entity":"a","parameter":"size"})],
    );
    doc["design"]["parameters"] = json!([{"id":"size","scope":"part","position":0,"name":"Radius",
        "owner":{"kind":"feature","value":"f"},
        "kind":{"kind":"quantity","value":{"length":1,"mass":0,"angle":0,"time":0}},
        "unit":[{"symbol":"mm","power":1}],"value":{"kind":"number","value":3.0},
        "definition":{"kind":"expression","value":{"kind":"source","dialect":{"kind":"fusion"},
            "tokens":[{"kind":"text","value":"width / 2"}],"unplaced":[]}}}]);
    let binding = json!({"kind":"parameter","value":"size"});
    for (relation, definition, angle) in [
        (
            json!({"kind":"radial","value":{"of":"a","measure":"radius","value":binding}}),
            json!({"kind":"radius","entity":"a","parameter":"size"}),
            false,
        ),
        (
            json!({"kind":"radial","value":{"of":"a","measure":"diameter","value":binding}}),
            json!({"kind":"diameter","entity":"a","parameter":"size"}),
            false,
        ),
        (
            json!({"kind":"distance","value":{"a":operand("a"),"b":operand("b"),"value":binding}}),
            json!({"kind":"distance","entities":["a","b"],"parameter":"size"}),
            false,
        ),
        (
            json!({"kind":"angle","value":{"between":{"kind":"between","value":[operand("a"),operand("b")]},"value":binding}}),
            json!({"kind":"angle","first":"a","second":"b","parameter":"size"}),
            true,
        ),
    ] {
        let mut case = doc.clone();
        case["design"]["sketch_constraints"][0]["relation"] = relation;
        case["model"]["sketch_constraints"][0]["definition"] = definition;
        if angle {
            case["design"]["parameters"][0]["kind"]["value"] =
                json!({"length":0,"mass":0,"angle":1,"time":0});
            case["design"]["parameters"][0]["unit"] = json!([{"symbol":"rad","power":1}]);
        }
        let view = ReadView::from_test_document(case);
        let result = read(&view, "part", baseline);
        assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
        assert_eq!(result.rows[0].rows, view.model().rows("sketch_constraints"));
        assert_eq!(result.rows[0].parameters[0].id, "size");
        assert_eq!(result.rows[0].parameters[0].entry.expression, "width / 2");
    }
}
fn refuses(doc: Value, reason: &str) {
    let view = ReadView::from_test_document(doc);
    let expected = baseline_for(&view);
    let result = read(&view, "part", baseline);
    assert_eq!(result.source, Source::Legacy);
    assert_eq!(result.rows, expected, "no complete prefix may escape");
    match result.fallback {
        Some(Fallback::Incomplete(message)) => assert!(message.contains(reason), "{message}"),
        other => panic!("{other:?}"),
    }
}
fn good() -> Value {
    json!({"kind":"horizontal","value":{"a":operand("a")}})
}
#[test]
fn native_and_unhandled_families_decline_after_a_valid_prefix() {
    for family in [
        "native",
        "offset",
        "pattern",
        "polygon",
        "slot",
        "pierce",
        "weight",
        "length",
        "fixed_length",
        "fixed_angle",
        "equal_distance",
    ] {
        refuses(
            document(
                vec![good(), json!({"kind":family,"value":{}})],
                vec![
                    json!({"kind":"horizontal","entity":"a"}),
                    json!({"kind":"native","native_kind":"generic"}),
                ],
            ),
            family,
        );
    }
}
#[test]
fn missing_operands_and_outside_entities_decline() {
    for body in [
        json!({}),
        json!({"a":operand("missing")}),
        json!({"a":{"kind":"frame","value":"origin"}}),
    ] {
        refuses(
            document(vec![json!({"kind":"horizontal","value":body})], vec![]),
            "constraint",
        );
    }
}
#[test]
fn duplicate_ids_and_missing_sketches_decline() {
    let mut doc = document(vec![good(), good()], vec![]);
    doc["design"]["sketch_constraints"][1]["id"] = json!("c0");
    refuses(doc, "ambiguous");
    let mut doc = document(vec![good()], vec![]);
    doc["design"]["sketch_constraints"][0]["sketch"] = json!("missing");
    refuses(doc, "missing sketch");
}
#[test]
fn optional_activity_is_copied_without_solve_status() {
    let mut doc = document(
        vec![good()],
        vec![json!({"kind":"horizontal","entity":"a"})],
    );
    doc["design"]["sketch_constraints"][0]["active"] = json!({"kind":"literal","value":false});
    doc["model"]["sketch_constraints"][0]["active"] = json!(false);
    let view = ReadView::from_test_document(doc);
    let result = read(&view, "part", baseline);
    assert_eq!(result.rows, baseline_for(&view));
    for key in ["status", "driving", "virtual_space"] {
        assert!(result.rows[0].rows[0].get(key).is_none());
    }
}
#[test]
fn unsupported_settings_and_dimensions_decline() {
    let mut doc = document(vec![good()], vec![]);
    doc["design"]["sketch_constraints"][0]["native_options"] = json!({"virtual":true});
    refuses(doc, "native_options");
    for value in [
        json!({"kind":"parameter","value":"missing"}),
        json!({"kind":"negated","value":"missing"}),
    ] {
        refuses(
            document(
                vec![json!({"kind":"radial","value":{"of":"a","measure":"radius","value":value}})],
                vec![],
            ),
            "radial",
        );
    }
}
#[test]
fn value_depth_and_count_are_bounded() {
    assert!(bounded(&json!([1, 2, 3]), 0, &mut 2).is_err());
    let mut budget = MAX_VALUES;
    assert!(bounded(&Value::Null, 17, &mut budget).is_err());
    let mut doc = document(vec![], vec![]);
    doc["design"]["sketch_constraints"] = json!(vec![Value::Null; MAX_RECORDS + 1]);
    refuses(doc, "too many");
}
#[test]
fn scope_collisions_and_missing_scope_use_boundary_fallback() {
    let mut doc = document(vec![good()], vec![]);
    doc["design"]["scopes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"definition":"part","roots":[]}));
    let view = ReadView::from_test_document(doc);
    assert_eq!(
        read(&view, "part", baseline).fallback,
        Some(Fallback::AmbiguousScope)
    );
    assert_eq!(
        read(&view, "elsewhere", baseline).fallback,
        Some(Fallback::MissingScope)
    );
}
