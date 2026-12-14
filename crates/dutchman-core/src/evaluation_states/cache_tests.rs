//! Synthetic cache identities intentionally share no prefix with scope or feature IDs.
use super::*;
use crate::ir_retain;

fn fixture() -> (cadmpeg_ir::CadIr, Value, Vec<Value>) {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let geometry = serde_json::to_value(&ir.geometry).unwrap();
    let mut scopes = Vec::new();
    let mut containers = Vec::new();
    let mut design_features = Vec::new();
    let mut model_features = Vec::new();
    let mut evaluations = Vec::new();
    for (scope,root,ids,first,last,name) in [
        ("synthetic:products:product-definition#1","synthetic:layout:container#31",["synthetic:member-A:feature#1","synthetic:member-A:feature#2"],"cache:design:evaluation#91","cache:design:evaluation#17","Embedded body"),
        ("synthetic:products:product-definition#2","synthetic:layout:container#88",["synthetic:member-B:feature#1","synthetic:member-B:feature#2"],"cache:design:evaluation#44","cache:design:evaluation#3","Main body"),
    ] {
        scopes.push(json!({"definition":scope,"roots":[root],"active_arrangements":[],"occurrences":{},"current":[],"unproduced":[]}));
        containers.push(json!({"kind":"ordered","value":{"id":root,"kind":"timeline",
            "members":ids.iter().map(|id|json!({"kind":"feature","value":id})).collect::<Vec<_>>(),"folders":[],"rollback":{"kind":"end"}}}));
        for (ordinal,id) in ids.into_iter().enumerate() {
            design_features.push(json!({"id":id,"definition":{"operation":{"kind":"native","value":{"kind":"synthetic","native_options":{},"source_settings":{}}}}}));
            model_features.push(json!({"id":id,"ordinal":ordinal,"suppressed":false,
                "definition":{"kind":"operation","value":{"kind":"extrude","value":{"op":"new_body"}}}}));
        }
        let mut shape = geometry.clone();
        shape["bodies"][0]["name"] = json!(name);
        let evaluation = |id: &str,feature: &str,base: Value,records: Value|json!({"id":id,"scope":scope,"status":"current",
            "of":{"kind":"state","value":{"kind":"after","value":{"kind":"feature","value":feature}}},
            "content":{"base":base,"delta":{"records":records,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}});
        // Own state inherits its earlier evaluation; arena order is deliberately reversed.
        evaluations.push(evaluation(last,ids[1],json!({"kind":"evaluation","value":first}),json!({})));
        evaluations.push(evaluation(first,ids[0],json!({"kind":"empty"}),shape));
    }
    ir.design = serde_json::from_value(json!({"scopes":scopes,"containers":containers,"features":design_features,"evaluations":evaluations})).unwrap();
    // Populate the public typed cache arena explicitly; the regression must not
    // assume that a parent document's cache serialization/deserialization keeps it.
    ir.design.evaluations = serde_json::from_value(json!(evaluations)).unwrap();
    assert_eq!(ir.design.evaluations.len(),4);
    let model = json!({"features":model_features,"product_definitions":[
        {"id":"synthetic:products:product-definition#1","kind":"part"},
        {"id":"synthetic:products:product-definition#2","kind":"part"} ]});
    (ir,model,model_features)
}

#[test]
fn typed_two_scope_caches_reach_both_snapshot_paths_and_feature_readers() {
    let (ir,model,features) = fixture();
    let value = crate::ir_wire::to_value(&ir).unwrap();
    let text: Value = serde_json::from_str(&crate::ir_wire::to_string(&ir).unwrap()).unwrap();
    assert_eq!(value["design"]["evaluations"],text["design"]["evaluations"]);
    assert_eq!(value["design"]["evaluations"].as_array().unwrap().len(),4);
    for (index,name) in [(1,"Embedded body"),(3,"Main body")] {
        let states = resolve_in(&value["design"],&model,&features[index]).unwrap();
        assert_eq!(states.input.unwrap()["bodies"][0]["name"],name);
        assert_eq!(states.result.unwrap()["bodies"][0]["name"],name);
        let counts = feature_counts(&value["design"],&model,&features[index]).unwrap();
        assert_eq!(counts["document_evaluations"],4);
        assert_eq!(counts["scope_evaluations"],2);
        assert_eq!(counts["own_after_evaluations"],1);
        assert_eq!(counts["earlier_evaluations"],1);
    }
    let counts = inventory(&ir,&value["design"]);
    assert_eq!(counts["typed_total_evaluations"],4);
    assert_eq!(counts["snapshot_total_evaluations"],4);
    assert!(counts["scopes"].as_array().unwrap().iter().all(|scope|
        scope["typed_evaluations"]==2 && scope["snapshot_evaluations"]==2));
    let anonymous = serde_json::to_string(&counts).unwrap();
    assert!(!anonymous.contains("synthetic:") && !anonymous.contains("cache:") && !anonymous.contains("body"));
}

#[test]
fn component_retention_uses_evaluation_scope_not_cache_record_identity() {
    let (mut ir,model,features) = fixture();
    let main = "synthetic:products:product-definition#2";
    let keep = |id: &str|id==main || id=="synthetic:layout:container#88" || id=="synthetic:member-B:feature#2";
    assert!(ir.design.evaluations.iter().all(|evaluation| !keep(evaluation.id.as_str())));
    let selected = ir_retain::design(&ir.design,&keep);
    assert_eq!(selected.evaluations.len(),2);
    assert!(selected.evaluations.iter().all(|evaluation|evaluation.scope.as_str()==main));
    ir.design=selected;
    ir.fragment=true;
    let snapshot = crate::ir_wire::to_value(&ir).unwrap();
    let states = resolve_in(&snapshot["design"],&model,&features[3]).unwrap();
    assert_eq!(states.input.unwrap()["bodies"][0]["name"],"Main body");
    assert_eq!(states.result.unwrap()["bodies"][0]["name"],"Main body");
    let counts = feature_counts(&snapshot["design"],&model,&features[3]).unwrap();
    assert_eq!(counts["own_after_evaluations"],1);
    assert_eq!(counts["earlier_evaluations"],1);
}

#[test]
fn unavailable_snapshot_counts_are_not_reported_as_zero_source_evaluations() {
    let (ir,_,_) = fixture();
    let counts = inventory(&ir,&Value::Null);
    assert_eq!(counts["typed_total_evaluations"],4);
    assert_eq!(counts["snapshot_available"],false);
    assert!(counts["snapshot_total_evaluations"].is_null());
    assert!(counts["scopes"].as_array().unwrap().iter().all(|scope|scope["snapshot_evaluations"].is_null()));
}
