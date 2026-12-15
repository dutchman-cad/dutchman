use super::*;
use crate::ir_read::Fallback;

fn document() -> Value {
    let mut doc = json!({"design":{
        "scopes":[{"definition":"part","roots":["root"]}],
        "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"f"}],"rollback":{"kind":"end"}}}],
        "features":[{"id":"f","definition":{"operation":{"kind":"move_face","value":{
            "faces":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"face","value":"face"}}]}},
            "motion":{"kind":"offset","distance":2.5}}}}}],
        "evaluations":[{"id":"input","scope":"part","status":"current",
            "of":{"kind":"state","value":{"kind":"before","value":{"kind":"feature","value":"f"}}},
            "content":{"base":{"kind":"empty"},"delta":{"records":{"faces":[{"id":"face"}]},
                "removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}}]
    }});
    let geometry =
        serde_json::to_value(cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap();
    doc["design"]["features"][0]["definition"]["operation"]["value"]["faces"]["picks"]["value"]
        [0]["target"]["value"] = geometry["faces"][0]["id"].clone();
    doc["design"]["evaluations"][0]["content"]["delta"]["records"] = geometry;
    doc
}

#[test]
fn motions_and_cached_rules_read_without_legacy() {
    for motion in [
        json!({"kind":"offset","distance":2.5}),
        json!({"kind":"translate","direction":{"x":1,"y":0,"z":0},"distance":3}),
        json!({"kind":"rotate","axis_origin":{"x":0,"y":0,"z":0},"axis_dir":{"x":0,"y":0,"z":1},"angle":0.4}),
    ] {
        for rule in [false, true] {
            let mut doc = document();
            doc["design"]["features"][0]["definition"]["operation"]["value"]["motion"] =
                motion.clone();
            if rule {
                let picks = &mut doc["design"]["features"][0]["definition"]["operation"]["value"]
                    ["faces"]["picks"];
                *picks = json!({"kind":"rule","value":{"resolved":picks["value"]}});
            }
            let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
            assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
            assert_eq!(
                result.rows[0].operation["value"]["motion"],
                normalize_motion(&motion).unwrap()
            );
            assert_eq!(
                result.rows[0].operation["value"]["faces"]["value"]["faces"],
                json!([
                    document()["design"]["evaluations"][0]["content"]["delta"]["records"]["faces"]
                        [0]["id"]
                ])
            );
        }
    }
}

#[test]
fn failures_keep_the_whole_scope_and_reason() {
    let baseline = read(
        &ReadView::from_test_document(document()),
        "part",
        |_| vec![],
    )
    .rows;
    assert_eq!(baseline.len(), 1);
    for (pointer, value, reason) in [
        ("/design/evaluations/0/status", json!("stale"), "stale"),
        (
            "/design/evaluations/0/content/base",
            json!({"kind":"evaluation","value":"input"}),
            "cyclic",
        ),
        (
            "/design/evaluations/0/content/delta/records/faces",
            json!([]),
            "faces",
        ),
        (
            "/design/features/0/definition/operation/value/faces/at/kind",
            json!("final"),
            "own input",
        ),
        (
            "/design/features/0/definition/operation/value/motion/kind",
            json!("transform"),
            "motion",
        ),
        ("/design/features/0/placement", json!({}), "placement"),
        (
            "/design/containers/0/value/rollback",
            json!({"kind":"before","value":{"kind":"feature","value":"f"}}),
            "rollback",
        ),
    ] {
        let mut doc = document();
        if pointer.ends_with("placement") {
            doc["design"]["features"][0]["placement"] = value;
        } else {
            *doc.pointer_mut(pointer).unwrap() = value;
        }
        let result = read(&ReadView::from_test_document(doc), "part", |_| {
            baseline.clone()
        });
        assert_eq!(result.source, Source::Legacy);
        assert_eq!(result.rows, baseline);
        assert!(
            matches!(result.fallback, Some(Fallback::Incomplete(ref r)) if r.contains(reason)),
            "{:?}",
            result.fallback
        );
    }
}

#[test]
fn duplicates_and_bounds_refuse_atomically() {
    for arena in ["features", "evaluations", "scopes"] {
        let mut doc = document();
        let rows = doc["design"][arena].as_array_mut().unwrap();
        rows.push(rows[0].clone());
        let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
        assert_eq!(result.source, Source::Legacy);
        assert!(result.fallback.is_some());
    }
    let mut doc = document();
    doc["design"]["features"] = json!(vec![json!({}); 100_001]);
    let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
    assert!(matches!(result.fallback, Some(Fallback::Incomplete(ref r)) if r.contains("too many")));
}

#[test]
fn a_late_incomplete_operation_discards_the_design_prefix() {
    let baseline = read(
        &ReadView::from_test_document(document()),
        "part",
        |_| vec![],
    )
    .rows;
    let mut doc = document();
    let mut second = doc["design"]["features"][0].clone();
    second["id"] = json!("later");
    second["definition"]["operation"]["value"]["faces"]["picks"] = json!({"kind":"rule"});
    doc["design"]["features"]
        .as_array_mut()
        .unwrap()
        .push(second);
    doc["design"]["containers"][0]["value"]["members"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"feature","value":"later"}));
    let result = read(&ReadView::from_test_document(doc), "part", |_| {
        baseline.clone()
    });
    assert_eq!(result.rows, baseline);
    assert_eq!(result.source, Source::Legacy);
    assert!(
        matches!(result.fallback, Some(Fallback::Incomplete(ref r)) if r.contains("selection"))
    );
}

#[test]
fn dimension_bindings_and_nested_records_are_bounded() {
    let mut doc = document();
    doc["design"]["features"][0]["definition"]["operation"]["value"]["motion"]["distance"] =
        json!({"kind":"parameter","value":"distance"});
    let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
    assert!(matches!(result.fallback, Some(Fallback::Incomplete(ref r)) if r.contains("distance")));
    let mut doc = document();
    let mut deep = json!(null);
    for _ in 0..100 {
        deep = json!([deep]);
    }
    doc["design"]["features"][0]["native_ref"] = deep;
    let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
    assert!(matches!(result.fallback, Some(Fallback::Incomplete(_))));
}

#[test]
fn suppression_keeps_literal_state_and_refuses_parameter_bindings() {
    let mut doc = document();
    doc["design"]["features"][0]["suppressed"] = json!({"kind":"literal","value":true});
    let result = read(
        &ReadView::from_test_document(doc.clone()),
        "part",
        |_| vec![],
    );
    assert_eq!(result.source, Source::Design);
    assert_eq!(result.rows[0].feature["suppressed"], json!(true));
    doc["design"]["features"][0]["suppressed"] = json!({"kind":"parameter","value":"state"});
    let result = read(&ReadView::from_test_document(doc), "part", |_| vec![]);
    assert!(
        matches!(result.fallback, Some(Fallback::Incomplete(ref r)) if r.contains("suppression"))
    );
}
