use super::*;

// A box 10 wide, deep and high. Its front top edge runs along x at y = 0, its back top edge at
// y = 10. A fillet of radius 2 replaces an edge with a round face and a rail on each side.

fn at(x: f64, y: f64, z: f64) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn line(id: &str, start: [f64; 3], end: [f64; 3], faces: [&str; 2]) -> Value {
    let [a, b, c] = start;
    let [d, e, f] = end;
    json!({"edge": id, "curve_kind": "line", "start": at(a, b, c), "end": at(d, e, f),
        "interior": at((a + d) / 2.0, (b + e) / 2.0, (c + f) / 2.0), "faces": faces})
}

fn plane(face: &str, origin: [f64; 3], normal: [f64; 3]) -> Value {
    let [a, b, c] = origin;
    let [d, e, f] = normal;
    json!({"face": face, "surface": {"kind": "plane", "origin": at(a, b, c),
        "normal": at(d, e, f)}})
}

fn round(face: &str, y: f64) -> Value {
    json!({"face": face, "surface": {"kind": "cylinder", "origin": at(0.0, y, 8.0),
        "axis": at(1.0, 0.0, 0.0), "radius": 2.0}})
}

fn walls() -> Vec<Value> {
    vec![
        plane("top", [0.0, 0.0, 10.0], [0.0, 0.0, 1.0]),
        plane("front", [0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        plane("back", [0.0, 10.0, 0.0], [0.0, 1.0, 0.0]),
    ]
}

fn front_edge() -> Value {
    line(
        "front-edge",
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        ["top", "front"],
    )
}

fn back_edge() -> Value {
    line(
        "back-edge",
        [0.0, 10.0, 10.0],
        [10.0, 10.0, 10.0],
        ["top", "back"],
    )
}

fn front_rails() -> [Value; 2] {
    [
        line("r1", [0.0, 2.0, 10.0], [10.0, 2.0, 10.0], ["top", "round"]),
        line("r2", [0.0, 0.0, 8.0], [10.0, 0.0, 8.0], ["front", "round"]),
    ]
}

fn back_rails() -> [Value; 2] {
    [
        line("r3", [0.0, 8.0, 10.0], [10.0, 8.0, 10.0], ["top", "round2"]),
        line(
            "r4",
            [0.0, 10.0, 8.0],
            [10.0, 10.0, 8.0],
            ["back", "round2"],
        ),
    ]
}

/// The shape after a fillet of the front top edge only.
fn front_filleted() -> Value {
    let mut faces = walls();
    faces.push(round("round", 2.0));
    let mut edges = front_rails().to_vec();
    edges.push(back_edge());
    json!({"face_geometry": faces, "edge_geometry": edges})
}

fn state(edges: Vec<Value>, after: Option<Value>) -> Value {
    let ids: Vec<_> = edges.iter().map(|edge| edge["edge"].clone()).collect();
    let mut state = json!({"id": "input", "input_of": "f", "edges": ids,
        "face_geometry": walls(), "edge_geometry": edges});
    if let Some(after) = after {
        state[RESULT] = after;
    }
    state
}

fn unresolved(candidates: &[&str]) -> Value {
    let reason = if candidates.is_empty() {
        "not_found"
    } else {
        "multiple_candidates"
    };
    let candidates: Vec<_> = candidates
        .iter()
        .map(|edge| json!({"kind": "edge", "value": edge}))
        .collect();
    json!({"target": {"kind": "native", "value": {}},
        "resolution": {"kind": "unresolved", "reason": reason, "candidates": candidates}})
}

fn fillet(picks: Vec<Value>) -> Value {
    json!({"kind": "fillet", "value": {"sets": [{"edges":
        {"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}}}]}})
}

/// The edges the settled picks name, or the refusal of the one still open.
fn read(operation: &Value, state: &Value) -> Result<Vec<String>, String> {
    let settled = settle(operation, "f", std::slice::from_ref(state));
    let selection = &settled.as_ref().unwrap_or(operation)["value"]["sets"][0]["edges"];
    Ok(crate::design_history::ops::blend_picks(selection)?
        .into_iter()
        .map(|pick| {
            pick["resolved"][0]["value"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect())
}

#[test]
fn the_shape_after_a_fillet_says_which_candidate_it_replaced() {
    let state = state(vec![front_edge(), back_edge()], Some(front_filleted()));
    let operation = fillet(vec![unresolved(&["front-edge", "back-edge"])]);
    assert!(needed(&operation));
    assert_eq!(read(&operation, &state).unwrap(), ["front-edge"]);
}

#[test]
fn a_pick_with_no_candidate_takes_the_one_consumed_edge_left() {
    let state = state(vec![front_edge(), back_edge()], Some(front_filleted()));
    let operation = fillet(vec![unresolved(&[])]);
    assert_eq!(read(&operation, &state).unwrap(), ["front-edge"]);
}

#[test]
fn a_split_edge_is_read_whole_when_every_piece_was_consumed() {
    let pieces = vec![
        line("a", [0.0, 0.0, 10.0], [4.0, 0.0, 10.0], ["top", "front"]),
        line("b", [4.0, 0.0, 10.0], [10.0, 0.0, 10.0], ["top", "front"]),
        back_edge(),
    ];
    let state = state(pieces, Some(front_filleted()));
    let operation = fillet(vec![unresolved(&["a", "b"])]);
    assert_eq!(read(&operation, &state).unwrap(), ["a", "b"]);
}

#[test]
fn two_candidates_that_both_fit_are_refused_with_their_number() {
    let mut faces = walls();
    faces.push(round("round", 2.0));
    faces.push(round("round2", 8.0));
    let mut edges = front_rails().to_vec();
    edges.extend(back_rails());
    let after = json!({"face_geometry": faces, "edge_geometry": edges});
    let state = state(vec![front_edge(), back_edge()], Some(after));
    let operation = fillet(vec![unresolved(&["front-edge", "back-edge"])]);
    let refusal = read(&operation, &state).unwrap_err();
    assert!(refusal.contains("(2 candidates)"), "{refusal}");
    // Two picks with the same two candidates are both of them.
    let operation = fillet(vec![
        unresolved(&["front-edge", "back-edge"]),
        unresolved(&["front-edge", "back-edge"]),
    ]);
    assert_eq!(
        read(&operation, &state).unwrap(),
        ["back-edge", "front-edge"]
    );
}

#[test]
fn without_the_shape_after_the_step_nothing_is_settled() {
    let state = state(vec![front_edge(), back_edge()], None);
    let operation = fillet(vec![unresolved(&["front-edge", "back-edge"])]);
    assert!(settle(&operation, "f", std::slice::from_ref(&state)).is_none());
    let refusal = read(&operation, &state).unwrap_err();
    assert!(refusal.contains("(2 candidates)"), "{refusal}");
}

#[test]
fn a_named_pick_the_shapes_show_was_kept_refuses_the_comparison() {
    let state = state(vec![front_edge(), back_edge()], Some(front_filleted()));
    let kept = json!({"target": {"kind": "edge", "value": "back-edge"},
        "resolved": [{"kind": "edge", "value": "back-edge"}]});
    let operation = fillet(vec![kept, unresolved(&[])]);
    assert!(settle(&operation, "f", std::slice::from_ref(&state)).is_none());
}

#[test]
fn an_arc_is_replaced_by_rails_about_its_axis() {
    let arc = |id: &str, radius: f64, z: f64, faces: [&str; 2]| {
        let half = std::f64::consts::FRAC_1_SQRT_2 * radius;
        json!({"edge": id, "curve_kind": "circle", "start": at(radius, 0.0, z),
            "end": at(0.0, radius, z), "interior": at(half, half, z), "faces": faces,
            "carrier": {"curve": {"kind": "circle", "center": at(0.0, 0.0, z),
                "axis": at(0.0, 0.0, 1.0), "radius": radius}}})
    };
    let lid = plane("lid", [0.0, 0.0, 10.0], [0.0, 0.0, 1.0]);
    let side = json!({"face": "side", "surface": {"kind": "cylinder", "radius": 5.0}});
    let torus = json!({"face": "torus", "surface": {"kind": "torus"}});
    let before = json!({"id": "input", "input_of": "f", "edges": ["arc"],
        "face_geometry": [lid, side], "edge_geometry": [arc("arc", 5.0, 10.0, ["lid", "side"])],
        RESULT: {"face_geometry": [lid, side, torus], "edge_geometry": [
            arc("r1", 3.0, 10.0, ["lid", "torus"]), arc("r2", 5.0, 8.0, ["side", "torus"])]}});
    let operation = fillet(vec![unresolved(&[])]);
    assert_eq!(read(&operation, &before).unwrap(), ["arc"]);
}
