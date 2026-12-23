#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;

const FEATURE: &str = "test:design:feature#2";

fn plane(x: f64, z: f64, up: f64) -> Value {
    json!({"kind": "plane", "origin": {"x": x, "y": 0.0, "z": z},
        "normal": {"x": 0.0, "y": 0.0, "z": up}, "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}})
}

/// Two faces in the plane at height 5, stated from different origins and sides, and one below.
fn state() -> Value {
    json!({"id": "input", "input_of": FEATURE, "faces": ["left", "right", "below"],
        "face_geometry": [
            {"face": "left", "surface": plane(0.0, 5.0, 1.0), "reversed": false},
            {"face": "right", "surface": plane(20.0, 5.0, -1.0), "reversed": true},
            {"face": "below", "surface": plane(0.0, 0.0, 1.0), "reversed": true}]})
}

fn pick(face: &str, surface: Value) -> Value {
    json!({"target": {"kind": "native", "value": {}},
        "witness": {"curves": [], "surface": surface},
        "resolved": [{"kind": "face", "value": face}]})
}

fn seed(number: u64) -> Value {
    json!({"target": {"kind": "native", "value": {}},
        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [number]}}})
}

fn extrude(picks: Vec<Value>) -> Value {
    json!({"kind": "extrude", "value": {
        "profile": {"at": {"kind": "input"}, "picks": {"kind": "rule", "value": {
            "terms": [{"rule": {"kind": "native", "value": OPERAND_GROUP}, "seeds": [seed(7)]}],
            "excluded": [], "resolved": picks}}},
        "output": {"body": {"kind": "solid"}}}})
}

fn run(operation: &Value, state: &Value) -> Result<Vec<String>, String> {
    let restated = restate(operation, FEATURE, std::slice::from_ref(state)).unwrap()?;
    let profile = &restated["value"]["profile"];
    assert_eq!(profile["at"], json!({"kind": "input"}));
    assert_eq!(profile["picks"]["kind"], "named");
    Ok(rows(&profile["picks"], "value")
        .map(|pick| pick["resolved"][0]["value"].as_str().unwrap().to_owned())
        .collect())
}

fn refusal(operation: &Value, state: &Value) -> String {
    run(operation, state).unwrap_err()
}

#[test]
fn a_face_the_input_holds_on_the_stated_plane_is_the_profile() {
    // The name tells two faces of one plane apart, from any origin and either side of it.
    for face in ["left", "right"] {
        for surface in [plane(0.0, 5.0, 1.0), plane(-3.0, 5.0, -1.0)] {
            let operation = extrude(vec![pick(face, surface)]);
            assert_eq!(run(&operation, &state()), Ok(vec![face.to_owned()]));
        }
    }
    let both = extrude(vec![
        pick("left", plane(0.0, 5.0, 1.0)),
        pick("right", plane(0.0, 5.0, 1.0)),
    ]);
    assert_eq!(
        run(&both, &state()),
        Ok(vec!["left".to_owned(), "right".to_owned()])
    );
}

#[test]
fn only_an_extrude_with_a_ruled_profile_is_restated() {
    let states = [state()];
    let mut operation = extrude(vec![pick("left", plane(0.0, 5.0, 1.0))]);
    operation["kind"] = json!("revolve");
    assert!(restate(&operation, FEATURE, &states).is_none());
    operation["kind"] = json!("extrude");
    operation["value"]["profile"]["picks"] = json!({"kind": "named", "value": []});
    assert!(restate(&operation, FEATURE, &states).is_none());
}

#[test]
fn a_name_of_another_state_needs_the_only_face_on_the_plane() {
    // A later step can rename a face, or trim it: its outline is the one before this step.
    let below = extrude(vec![pick("later", plane(9.0, 0.0, 1.0))]);
    assert_eq!(run(&below, &state()), Ok(vec!["below".to_owned()]));
    let shared = extrude(vec![pick("later", plane(0.0, 5.0, 1.0))]);
    assert!(refusal(&shared, &state()).contains("several faces on the plane"));
    let nowhere = extrude(vec![pick("later", plane(0.0, 8.0, 1.0))]);
    assert!(refusal(&nowhere, &state()).contains("not on the body before this step"));
    // A face on the plane that could not be read may be the one.
    let mut unread = state();
    unread["unsampled_faces"] = json!([{"face": "hidden", "surface": plane(2.0, 0.0, 1.0)}]);
    assert!(refusal(&below, &unread).contains("could not be read"));
}

#[test]
fn a_face_on_another_plane_or_without_an_outline_is_refused() {
    let moved = extrude(vec![pick("left", plane(0.0, 0.0, 1.0))]);
    assert!(refusal(&moved, &state()).contains("lies on another plane"));
    let mut unread = state();
    unread["faces"] = json!(["right", "below"]);
    unread["unsampled_faces"] = json!([{"face": "left", "surface": plane(0.0, 5.0, 1.0)}]);
    let left = extrude(vec![pick("left", plane(0.0, 5.0, 1.0))]);
    assert!(refusal(&left, &unread).contains("could not be read"));
    let mut repeated = state();
    repeated["faces"] = json!(["left", "left"]);
    assert!(refusal(&left, &repeated).contains("ambiguous"));
    let mut other = state();
    other["input_of"] = json!("test:design:feature#3");
    assert!(refusal(&left, &other).contains("before this step could not be read"));
}

#[test]
fn an_incomplete_rule_says_what_is_missing() {
    let whole = extrude(vec![pick("left", plane(0.0, 5.0, 1.0))]);
    let rule = "/value/profile/picks/value";
    let off = json!({"kind": "off"});
    for (at, value, expected) in [
        ("/resolved", json!([]), "does not state which faces"),
        ("/excluded", json!([seed(8)]), "leaves out some"),
        ("/terms", json!([]), "nothing to pick from"),
        ("/terms/0/seeds", json!([]), "did not resolve"),
        (
            "/terms/0/seeds",
            json!([seed(7), seed(8)]),
            "a face for only 1",
        ),
        (
            "/terms/0/rule",
            json!({"kind": "native", "value": "f3d:other"}),
            "kind of rule",
        ),
        ("/terms/0/rule", json!({"kind": "all"}), "kind of rule"),
        ("/resolved/0/resolved", json!([]), "did not resolve"),
        (
            "/resolved/0/resolved",
            json!([{"kind": "face", "value": "left"}, {"kind": "face", "value": "right"}]),
            "several faces",
        ),
        (
            "/resolved/0/resolved",
            json!([{"kind": "edge", "value": "e"}]),
            "other than a body face",
        ),
        (
            "/resolved/0/target",
            json!({"kind": "sketch", "value": "s"}),
            "other than a body face",
        ),
        (
            "/resolved/0/witness/surface",
            json!({"kind": "sphere"}),
            "not planar",
        ),
        (
            "/resolved/0/witness",
            Value::Null,
            "does not state the plane",
        ),
    ] {
        let mut operation = whole.clone();
        *operation.pointer_mut(&format!("{rule}{at}")).unwrap() = value;
        let reason = refusal(&operation, &state());
        assert!(reason.contains(expected), "{at}: {reason}");
    }
    for (at, key, value, expected) in [
        (
            "/terms/0",
            "propagation",
            json!({"kind": "connected"}),
            "goes on past",
        ),
        (
            "/terms/0/seeds/0",
            "resolution",
            json!({"kind": "unresolved", "reason": "not_found"}),
            "did not resolve",
        ),
        (
            "/resolved/0",
            "resolution",
            json!({"kind": "unresolved", "reason": "not_found"}),
            "did not resolve",
        ),
        (
            "/resolved/0",
            "context",
            json!({"kind": "occurrence"}),
            "context",
        ),
    ] {
        let mut operation = whole.clone();
        let row = operation.pointer_mut(&format!("{rule}{at}")).unwrap();
        row[key] = value;
        let reason = refusal(&operation, &state());
        assert!(reason.contains(expected), "{at}/{key}: {reason}");
    }
    let mut listed = whole.clone();
    listed["value"]["profile"]["picks"]["value"]["terms"][0]["propagation"] = off;
    assert_eq!(run(&listed, &state()), Ok(vec!["left".to_owned()]));
}

#[test]
fn a_face_picked_twice_a_thin_wall_and_another_state_are_refused() {
    let left = pick("left", plane(0.0, 5.0, 1.0));
    let twice = extrude(vec![left.clone(), left.clone()]);
    assert!(refusal(&twice, &state()).contains("twice"));
    let mut thin = extrude(vec![left.clone()]);
    thin["value"]["output"]["body"]["kind"] = json!("thin");
    assert!(refusal(&thin, &state()).contains("thin extrude"));
    let mut later = extrude(vec![left]);
    later["value"]["profile"]["at"] = json!({"kind": "output"});
    assert!(refusal(&later, &state()).contains("other than its input"));
}
