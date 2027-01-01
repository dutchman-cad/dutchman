use dutchman_module::{history::Operation, Report};
use serde_json::Value;

#[test]
fn additional_operation_records() {
    let rows: Vec<Value> = serde_json::from_str(include_str!("additional-operations.json")).unwrap();
    for row in rows {
        let operation: Operation = serde_json::from_value(row.clone()).unwrap();
        assert!(!matches!(operation, Operation::Unknown(_)), "{row}");
        assert_eq!(Some(operation.kind()), row.get("kind").and_then(Value::as_str));
    }
}

#[test]
fn schema_kind_vocabulary_is_reviewed() {
    let schema: Value = serde_json::from_str(include_str!("../../../docs/schemas/dutchman.history-1.schema.json")).unwrap();
    for branch in schema["$defs"]["operation"]["oneOf"].as_array().unwrap() {
        let kind = &branch["properties"]["kind"];
        if let Some(word) = kind.get("const").and_then(Value::as_str) {
            assert!(Operation::knows_kind(word), "Missing operation: {word}");
        }
        if let Some(words) = kind.get("enum").and_then(Value::as_array) {
            for word in words {
                assert!(Operation::knows_kind(word.as_str().unwrap()));
            }
        }
    }
}

#[test]
fn unknown_operations_cannot_be_reported_as_mapped() {
    let history = dutchman_module::history::History::from_json(br#"{
        "schema":"dutchman.history/1","source":{"format":"synthetic"},
        "units":{"length":"mm","angle":"rad"},"state":"read",
        "parameters":[],"sketches":[],"bodies":[],"notes":[],
        "steps":[{"id":"s1","name":"New operation","suppressed":null,
            "rolled_back":false,"operation":{"kind":"future_operation"}}]
    }"#).unwrap();
    let mut report = Report::new(&history);
    report.mapped("s1");
    assert_eq!(report.to_json()["steps"][0]["outcome"], "dropped");
    let mut report = Report::new(&history);
    report.frozen("s1", "Kept the stored shape.");
    assert_eq!(report.to_json()["steps"][0]["outcome"], "frozen");
}

#[test]
fn shape_changing_words_are_not_mapped() {
    for text in [
        r#"{"kind":"combine","operation":"future","target":{"stated":"all"},"tools":{"stated":"all"},"keep_tools":false}"#,
        r#"{"kind":"delete_bodies","bodies":{"stated":"all"},"removes":"future"}"#,
        r#"{"kind":"split_body","bodies":{"stated":"all"},"tool":{"kind":"plane","step":"s1"},"tool_extended":false,"pieces_kept":"future"}"#,
    ] {
        let operation: Operation = serde_json::from_str(text).unwrap();
        assert!(operation.unread_reason().is_some(), "{text}");
    }
}

#[test]
fn constraint_kinds_cover_the_contract() {
    use dutchman_module::history::ConstraintKind;
    let schema: Value = serde_json::from_str(include_str!("../../../docs/schemas/dutchman.history-1.schema.json")).unwrap();
    for word in schema["$defs"]["constraint"]["properties"]["kind"]["enum"].as_array().unwrap() {
        let raw = serde_json::json!({"kind": word});
        let kind: ConstraintKind = serde_json::from_value(raw).unwrap();
        assert!(!matches!(kind, ConstraintKind::Unknown(_)));
    }
}

#[test]
fn text_preserves_unstated_style() {
    use dutchman_module::history::SketchShape;
    let shape: SketchShape = serde_json::from_str(r#"{
        "kind":"text", "says":"Plate", "at":[0,0], "angle":0,
        "font":null, "height":4, "weight":null, "italic":null,
        "width_factor":null, "horizontal":null, "vertical":null
    }"#).unwrap();
    let SketchShape::Text(text) = shape else { panic!("Expected sketch text"); };
    assert_eq!(text.says, "Plate");
    assert_eq!(text.font, None);
    assert_eq!(text.weight, None);
}

#[test]
fn profiles_and_paths_can_name_3d_curves() {
    use dutchman_module::history::{Path, Profile};
    let profile: Profile = serde_json::from_str(r#"{
        "kind":"curves_3d", "sketch":"k1", "curves":["c1"],
        "plane":{"origin":[0,0,0], "x_axis":[1,0,0], "y_axis":[0,1,0], "normal":[0,0,1]}
    }"#).unwrap();
    assert!(matches!(profile, Profile::Curves3d(_)));
    let path: Path = serde_json::from_str(r#"{
        "kind":"curves_3d", "sketch":"k1", "curves":["c1"], "path_direction":"as_listed"
    }"#).unwrap();
    assert!(matches!(path, Path::Curves3d(_)));
}
