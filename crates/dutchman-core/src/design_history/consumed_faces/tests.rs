use super::*;

fn at([x, y, z]: V) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn plane(face: &str, origin: V, normal: V) -> Value {
    json!({"face": face, "reversed": false,
        "surface": {"kind": "plane", "origin": at(origin), "normal": at(normal)}})
}

fn round(face: &str, x: f64) -> Value {
    json!({"face": face, "reversed": false, "surface": {"kind": "cylinder",
        "origin": at([x, 0., 0.]), "axis": at([0., 0., 1.]), "radius": 1.}})
}

fn shape(faces: Vec<Value>) -> Value {
    let ids: Vec<_> = faces.iter().map(|row| row["face"].clone()).collect();
    let owners: Vec<_> = ids
        .iter()
        .map(|face| json!({"face": face, "body": "body"}))
        .collect();
    json!({"id": "input", "input_of": "f", "faces": ids, "bodies": ["body"],
        "face_geometry": faces, "face_owners": owners, "unsampled_faces": []})
}

fn states(before: Vec<Value>, after: Vec<Value>) -> [Value; 1] {
    let mut state = shape(before);
    state[RESULT] = shape(after);
    [state]
}

/// A pick that states only the record of the source.
fn unread(record: u32) -> Value {
    json!({"target": {"kind": "native", "value": {}},
        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}})
}

fn read(record: u32, face: &str) -> Value {
    let mut pick = unread(record);
    pick["resolved"] = json!([{"kind": "face", "value": face}]);
    pick
}

fn selection(picks: Vec<Value>) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
}

fn delete(picks: Vec<Value>) -> Value {
    json!({"kind": "delete_faces", "value": {"faces": selection(picks),
        "heal": {"kind": "extend"}}})
}

fn extrude(op: &str, length: f64, picks: Vec<Value>) -> Value {
    json!({"kind": "extrude", "value": {"profile": selection(picks),
        "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
        "span": {"kind": "between", "start": {"kind": "at_origin"},
            "end": {"kind": "amount", "value": {"kind": "literal", "value": length}}},
        "output": {"body": {"kind": "solid"},
            "boolean": {"kind": "apply", "op": {"kind": op}}}}})
}

/// The faces the picks of `operation` name once settled.
fn named(operation: &Value, states: &[Value]) -> Option<Vec<String>> {
    let design = json!({});
    let settled = settle(operation, "f", states, &Binder::new(&design))?;
    let picks = settled
        .pointer(faces_of(operation)?)?
        .pointer("/picks/value")?;
    Some(
        picks
            .as_array()?
            .iter()
            .map(|pick| pick["resolved"][0]["value"].as_str().unwrap().to_owned())
            .collect(),
    )
}

fn walls() -> Vec<Value> {
    vec![
        plane("floor", [0., 0., 0.], [0., 0., -1.]),
        plane("side", [0., 0., 0.], [-1., 0., 0.]),
    ]
}

fn with(mut faces: Vec<Value>, more: Vec<Value>) -> Vec<Value> {
    faces.extend(more);
    faces
}

const UP: V = [0., 0., 1.];

/// Two pads in one plane, 10 above the floor.
fn pads() -> Vec<Value> {
    with(
        walls(),
        vec![
            plane("pad1", [0., 0., 10.], UP),
            plane("pad2", [20., 0., 10.], UP),
        ],
    )
}

fn caps(height: f64) -> Vec<Value> {
    vec![
        plane("cap1", [0., 0., height], UP),
        plane("cap2", [20., 0., height], UP),
        plane("new-side", [5., 0., 10.], [1., 0., 0.]),
    ]
}

#[test]
fn the_one_face_that_is_gone_is_the_deleted_one() {
    let states = states(with(walls(), vec![round("hole", 5.)]), walls());
    let operation = delete(vec![unread(1)]);
    assert!(needed(&operation));
    assert_eq!(named(&operation, &states).unwrap(), ["hole"]);

    // The settled pick is one the reader of the selection takes.
    let design = json!({});
    let settled = settle(&operation, "f", &states, &Binder::new(&design)).unwrap();
    let row = super::super::extent::input_faces(&settled["value"]["faces"], "f", &states).unwrap();
    assert_eq!(row["value"]["faces"], json!(["hole"]));
}

#[test]
fn a_deleted_face_that_could_not_be_sampled_still_counts() {
    let mut states = states(with(walls(), vec![round("hole", 5.)]), walls());
    let hole = states[0]["face_geometry"].as_array_mut().unwrap().pop();
    let other = round("other", 9.);
    states[0]["unsampled_faces"] = json!([hole]);
    states[0]["face_geometry"]
        .as_array_mut()
        .unwrap()
        .push(other);
    states[0]["face_owners"]
        .as_array_mut()
        .unwrap()
        .push(json!({"face": "other", "body": "body"}));
    // Two faces are gone, and one of them only as an unsampled one.
    let two = named(&delete(vec![unread(1)]), &states).unwrap();
    assert_eq!(two, ["hole", "other"]);
}

#[test]
fn a_kept_face_that_could_not_be_sampled_does_not_hide_the_deleted_one() {
    let mut states = states(with(walls(), vec![round("hole", 5.)]), walls());
    let bent = round("bent", 9.);
    let owner = json!({"face": "bent", "body": "body"});
    for at in ["", "/blend_result"] {
        let shape = states[0].pointer_mut(at).unwrap();
        shape["unsampled_faces"] = json!([bent]);
        shape["face_owners"]
            .as_array_mut()
            .unwrap()
            .push(owner.clone());
    }
    assert_eq!(named(&delete(vec![unread(1)]), &states).unwrap(), ["hole"]);
}

#[test]
fn another_count_or_change_proves_no_deleted_face() {
    // Nothing is gone, or fewer faces than were picked.
    let hole = || with(walls(), vec![round("a", 5.)]);
    let two = vec![unread(1), unread(2)];
    assert!(named(&delete(two), &states(hole(), walls())).is_none());
    assert!(named(&delete(vec![unread(1)]), &states(walls(), walls())).is_none());
    // The step makes a face, or gives a kept one another surface.
    let made = with(walls(), vec![round("new", 7.)]);
    let before = || with(walls(), vec![round("a", 5.)]);
    assert!(named(&delete(vec![unread(1)]), &states(before(), made)).is_none());
    let mut moved = walls();
    moved[0] = plane("floor", [0., 0., 1.], [0., 0., -1.]);
    assert!(named(&delete(vec![unread(1)]), &states(before(), moved)).is_none());
    // The face came back under another identity.
    let renamed = with(walls(), vec![round("c", 5.)]);
    assert!(named(&delete(vec![unread(1)]), &states(before(), renamed)).is_none());
    // A face whose surface is not stated could be the one.
    let mut unknown = states(before(), walls());
    unknown[0]["face_owners"]
        .as_array_mut()
        .unwrap()
        .push(json!({"face": "unstated", "body": "body"}));
    assert!(named(&delete(vec![unread(1)]), &unknown).is_none());
    // The shape after the step is not stored.
    assert!(named(&delete(vec![unread(1)]), &[shape(before())]).is_none());
}

#[test]
fn a_deletion_is_given_every_face_that_healing_took_away_too() {
    let holes = || {
        with(
            walls(),
            vec![round("a", 5.), round("b", 9.), round("c", 12.)],
        )
    };
    let gone = || states(holes(), walls());
    let one = delete(vec![unread(1)]);
    assert_eq!(named(&one, &gone()).unwrap(), ["a", "b", "c"]);
    // A pick that names its face keeps it, and has to be among them.
    let mixed = delete(vec![read(1, "b"), unread(2)]);
    assert_eq!(named(&mixed, &gone()).unwrap(), ["b", "a", "c"]);
    assert!(named(&delete(vec![read(1, "floor"), unread(2)]), &gone()).is_none());
    // One new face: the step did more than remove faces.
    let made = with(walls(), vec![round("new", 7.)]);
    assert!(named(&one, &states(holes(), made)).is_none());
    // An extrude does not take a neighbor away unexplained.
    let mut more = pads();
    more.push(plane("pad3", [40., 0., 10.], UP));
    let joined = states(more, with(walls(), caps(13.)));
    let picks = vec![unread(1), read(2, "pad1")];
    assert!(named(&extrude("join", 3., picks), &joined).is_none());
}

#[test]
fn every_named_pick_of_a_deletion_is_one_of_the_faces_that_are_gone() {
    let holes = with(walls(), vec![round("a", 5.), round("b", 9.)]);
    let states = states(holes, walls());
    let two = delete(vec![unread(1), unread(2)]);
    assert_eq!(named(&two, &states).unwrap(), ["a", "b"]);
    let mixed = delete(vec![unread(1), read(2, "a")]);
    assert_eq!(named(&mixed, &states).unwrap(), ["b", "a"]);
    // One face named twice, and a named face that stays.
    assert!(named(&delete(vec![unread(1), unread(1)]), &states).is_none());
    assert!(named(&delete(vec![unread(1), read(2, "floor")]), &states).is_none());
}

#[test]
fn a_join_and_a_cut_name_the_faces_they_start_from() {
    let picks = || vec![unread(1), read(2, "pad1")];
    let joined = states(pads(), with(walls(), caps(13.)));
    assert_eq!(
        named(&extrude("join", 3., picks()), &joined).unwrap(),
        ["pad2", "pad1"]
    );
    let cut = states(pads(), with(walls(), caps(7.)));
    assert_eq!(
        named(&extrude("cut", 3., picks()), &cut).unwrap(),
        ["pad2", "pad1"]
    );
}

#[test]
fn an_extrude_with_other_caps_names_no_face() {
    let picks = || vec![unread(1), read(2, "pad1")];
    let joined = || states(pads(), with(walls(), caps(13.)));
    // The caps are on the other side, or at another distance.
    assert!(named(&extrude("cut", 3., picks()), &joined()).is_none());
    assert!(named(&extrude("join", 4., picks()), &joined()).is_none());
    // One face has no cap: the step may have covered a face it does not start from.
    let mut one = caps(13.);
    one.remove(1);
    let one = states(pads(), with(walls(), one));
    assert!(named(&extrude("join", 3., picks()), &one).is_none());
    // Something of a picked face is left in its plane.
    let rest = with(caps(13.), vec![plane("rest", [2., 0., 10.], UP)]);
    let rest = states(pads(), with(walls(), rest));
    assert!(named(&extrude("join", 3., picks()), &rest).is_none());
    // The faces that are gone lie in two planes.
    let mut apart = pads();
    apart[3] = plane("pad2", [20., 0., 11.], UP);
    let apart = states(apart, with(walls(), caps(13.)));
    assert!(named(&extrude("join", 3., picks()), &apart).is_none());
}

#[test]
fn only_unread_face_picks_ask_for_the_shape_after_the_step() {
    // No pick says that the profile is made of faces and not of sketch regions.
    assert!(!needed(&extrude("join", 3., vec![unread(1)])));
    assert!(!needed(&delete(vec![read(1, "floor")])));
    let mut placed = unread(1);
    placed["witness"] = json!({"point": at([0., 0., 0.])});
    assert!(!needed(&delete(vec![placed])));
    let mut later = delete(vec![unread(1)]);
    later["value"]["faces"]["at"] = json!({"kind": "after", "value": "g"});
    assert!(!needed(&later));
}
