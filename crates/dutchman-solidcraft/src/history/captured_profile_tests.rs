//! Synthetic neutral checkpoints, including flattened copies and inactive configurations.
use super::{captured_centers, Context};
use dutchman_core::Model;
use serde_json::{json, Value};

const SCOPE: &str = "test:products:product-definition#1";
const OTHER: &str = "test:products:product-definition#2";
const FEATURE: &str = "test:design:feature#1";

fn evaluation(index: u32, scope: &str, configuration: Option<&str>, geometry: &Value) -> Value {
    let mut row = json!({
        "id":format!("test:design:evaluation#{index}"),"scope":scope,
        "status":"current",
        "of":{"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":FEATURE}}},
        "content":{"base":{"kind":"empty"},"delta":{"records":geometry,"removed":[],
            "names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}
    });
    if let Some(configuration) = configuration {
        row["configuration"] = json!(configuration);
    }
    row
}

fn source() -> Model {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.fragment = true;
    ir.design = cadmpeg_ir::document::Design::default();
    let scope = serde_json::from_value(json!({
        "definition":SCOPE,"roots":[],"active_arrangements":[],
        "occurrences":{},"current":[],"unproduced":[]
    }))
    .unwrap();
    ir.design.scopes.push(scope);
    let geometry = serde_json::to_value(&ir.geometry).unwrap();
    let cached = serde_json::from_value(evaluation(1, SCOPE, None, &geometry)).unwrap();
    ir.design.evaluations.push(cached);
    Model {
        preview: None,
        ir: ir.into(),
        fidelity: None,
        name: "Source".to_owned(),
        source_file: None,
        source_step: None,
        assembly: None,
        configuration_geometry: Default::default(),
        linked_copies: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

fn available(source: &Model, owner: Option<&str>) -> bool {
    let rows = json!({});
    let feature = json!({"id":FEATURE,"product_definition":owner});
    let mut ctx = Context::new(&rows);
    ctx.set_source(source);
    captured_centers(&feature, &ctx).is_some()
}

#[test]
fn inferred_profile_checkpoints_ignore_unretained_scopes_and_inactive_configurations() {
    let mut source = source();
    assert!(available(&source, Some(SCOPE)));
    let geometry = serde_json::to_value(&source.ir.geometry).unwrap();
    for (index, scope, configuration) in [
        (2, OTHER, None),
        (3, SCOPE, Some("test:design:configuration#1")),
    ] {
        let row = evaluation(index, scope, configuration, &geometry);
        let cached = serde_json::from_value(row).unwrap();
        source.ir.design.evaluations.push(cached);
    }
    assert!(available(&source, Some(SCOPE)));
    assert!(available(&source, None));
    assert!(!available(&source, Some(OTHER)));
}

#[test]
fn inferred_profile_checkpoints_keep_same_scope_ambiguity_refused() {
    let mut source = source();
    let geometry = serde_json::to_value(&source.ir.geometry).unwrap();
    let cached = serde_json::from_value(evaluation(2, SCOPE, None, &geometry)).unwrap();
    source.ir.design.evaluations.push(cached);
    assert!(!available(&source, Some(SCOPE)));
}
