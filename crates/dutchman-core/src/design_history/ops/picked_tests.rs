//! FreeCAD face picks and `UseAllEdges`, on a small synthetic input state.
#![allow(clippy::indexing_slicing)]
use super::blend_edges;
use serde_json::{json, Value};

const FEATURE: &str = "fcstd:design:feature#Chamfer";
const BASE: &str = "fcstd:design:feature#Pad";

/// Two faces of one body: a seam on `f1`, a tangent edge, and two sharp edges.
fn state() -> Value {
    let edge = |id: &str, faces: [&str; 2]| json!({"edge": id, "faces": faces});
    let mut tangent = edge("smooth", ["f1", "f2"]);
    tangent["smooth"] = json!(true);
    json!({
        "id": "input", "input_of": FEATURE, "input_after": BASE,
        "faces": ["f1", "f2"],
        "edges": ["a", "b", "seam", "smooth"],
        "edge_geometry": [edge("a", ["f1", "f2"]), edge("b", ["f2", "f3"]),
            edge("seam", ["f1", "f1"]), tangent],
        "face_owners": [{"face": "f1", "body": "solid"}, {"face": "f2", "body": "solid"}],
        "entity_names": [{"entity": {"kind": "face", "value": "f2"},
            "native": {"codec": "fcstd", "value": {"kind": "text", "value": "Face2"}}}],
    })
}

fn face(name: &str, resolved: Option<&str>) -> Value {
    let mut pick = json!({"target": {"kind": "native"},
        "native": {"codec": "fcstd", "value": {"kind": "text", "value": name}}});
    if let Some(id) = resolved {
        pick["resolved"] = json!([{"kind": "face", "value": id}]);
    }
    pick
}

fn named(pick: Value) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [pick]}})
}

fn every_edge(seed: &str) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "rule", "value": {
        "terms": [{"rule": {"kind": "of", "value": {"kind": "edge"}},
            "seeds": [{"target": {"kind": "feature_result", "value": seed}}]}],
        "excluded": []}}})
}

fn edges(selection: &Value, state: &Value) -> Result<Value, String> {
    blend_edges(selection, FEATURE, std::slice::from_ref(state))
        .map(|row| row["value"]["edges"].clone())
}

#[test]
fn a_picked_face_is_its_sharp_boundary_edges() {
    let state = state();
    assert_eq!(
        edges(&named(face("Face1", Some("f1"))), &state),
        Ok(json!(["a"]))
    );
    assert_eq!(
        edges(&named(face("Face2", None)), &state),
        Ok(json!(["a", "b"]))
    );
}

#[test]
fn a_face_without_all_of_its_edges_is_refused() {
    let state = state();
    assert!(edges(&named(face("Face3", Some("f3"))), &state).is_err());
    assert!(edges(&named(face("Face9", None)), &state).is_err());
}

#[test]
fn all_edges_means_every_sharp_edge_of_the_base() {
    let mut state = state();
    state["faces"] = json!(["f1", "f2", "f3"]);
    assert_eq!(edges(&every_edge(BASE), &state), Ok(json!(["a", "b"])));
    assert!(edges(&every_edge("fcstd:design:feature#Other"), &state).is_err());
    state["face_owners"][1]["body"] = json!("second");
    assert!(edges(&every_edge(BASE), &state).is_err());
}
