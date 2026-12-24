#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

const FEATURE: &str = "test:start:feature#2";
const LEFT: &str = "test:start:face#left";
const RIGHT: &str = "test:start:face#right";

fn plane(z: f64) -> Value {
    tilted(z, [0.0, 0.0, 1.0])
}

fn tilted(z: f64, normal: [f64; 3]) -> Value {
    json!({"kind": "plane", "origin": {"x": 1.0, "y": 2.0, "z": z},
        "normal": {"x": normal[0], "y": normal[1], "z": normal[2]},
        "u_axis": {"x": 0.0, "y": 1.0, "z": 0.0}})
}

/// A 10 mm square on the model's ground plane, and the shape before the step: two faces with
/// their surfaces, and no boundaries, so no face has a point From Object could pick.
fn model(left: Value, right: Value) -> Value {
    let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let entities: Vec<Value> = (0..4)
        .map(|at| {
            let (a, b): ([f64; 2], [f64; 2]) = (corners[at], corners[(at + 1) % 4]);
            json!({"id": format!("line{at}"), "sketch": "sketch", "construction": false,
                "geometry": {"kind": "line", "start": {"u": a[0], "v": a[1]},
                    "end": {"u": b[0], "v": b[1]}}})
        })
        .collect();
    json!({
        "features": [{"id": FEATURE, "ordinal": 2}],
        "sketches": [{"id": "sketch"}],
        "sketch_entities": entities,
        "feature_input_topologies": [{"id": "test:start:input", "input_of": FEATURE,
            "faces": [LEFT, RIGHT], "edges": [], "edge_geometry": [],
            "face_geometry": [{"face": LEFT, "reversed": false, "surface": left},
                {"face": RIGHT, "reversed": false, "surface": right}]}],
    })
}

fn from_face(offset: f64) -> Value {
    json!({"kind": "from_face", "offset": offset, "face": {"kind": "historical",
        "value": {"state": "test:start:input", "faces": [LEFT]}}})
}

fn blind(length: f64) -> Value {
    json!({"termination": {"kind": "blind", "length": length}})
}

fn one_sided(side: Value) -> Value {
    json!({"kind": "one_sided", "side": side})
}

/// The mapped extrude of the square, joined to an earlier body.
fn mapped(model: &Value, start: Value, extent: Value, forward: bool) -> Result<Value, String> {
    let entities = model["sketch_entities"].as_array().unwrap();
    let mut ctx = Context::testing(model);
    let frame = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let (row, sketch) =
        super::super::super::sketch::synthesized(1, "Base", frame, entities).unwrap();
    ctx.sketches.insert("sketch".to_owned(), sketch);
    ctx.builds = true;
    let direction = if forward {
        "profile_normal"
    } else {
        "reversed_profile_normal"
    };
    let definition = json!({
        "profile": {"kind": "planar", "value": {"kind": "sketch", "value": "sketch"}},
        "direction": {"kind": direction}, "start": start, "extent": extent, "op": "join",
    });
    super::super::map(&json!({"id": FEATURE, "ordinal": 2}), &definition, &mut ctx, &[row])
}

fn extent(start: Value, extent: Value, forward: bool) -> Value {
    let mut out = mapped(&model(plane(7.0), plane(7.0)), start, extent, forward).unwrap();
    assert!(take_note(&mut out), "{out}");
    assert!(out["extent"].get("from").is_none(), "{out}");
    out["extent"].clone()
}

#[test]
fn a_parallel_face_without_a_pick_starts_at_its_height() {
    for (forward, way) in [(true, "positive"), (false, "negative")] {
        let extent = extent(from_face(0.0), one_sided(blind(4.0)), forward);
        assert_eq!(extent["start_offset"], "7 mm");
        assert_eq!(extent["direction"], way);
        // The length counts from the start, not from the sketch.
        assert_eq!(extent["distance"], "4 mm");
    }
}

#[test]
fn the_offset_from_a_face_runs_along_the_travel() {
    for (forward, offset, height) in [
        (true, 2.0, "9 mm"),
        (true, -2.0, "5 mm"),
        (false, 2.0, "5 mm"),
        (false, -2.0, "9 mm"),
    ] {
        let extent = extent(from_face(offset), one_sided(blind(4.0)), forward);
        assert_eq!(extent["start_offset"], height, "{forward} {offset}");
        assert_eq!(extent["distance"], "4 mm");
    }
}

#[test]
fn a_start_height_goes_with_every_end() {
    let start = from_face(0.0);
    let all = json!({"termination": {"kind": "through_all"}});
    let through = extent(start.clone(), one_sided(all), true);
    assert_eq!(through["start_offset"], "7 mm");
    assert_eq!(through["through_all"], true);

    let middle = json!({"kind": "symmetric", "side": blind(6.0)});
    let both = extent(start.clone(), middle, true);
    assert_eq!(both["start_offset"], "7 mm");
    assert_eq!(both["direction"], "symmetric");
    assert_eq!(both["distance"], "6 mm");

    let sides = json!({"kind": "two_sided", "first": blind(4.0), "second": blind(1.5)});
    let two = extent(start.clone(), sides, true);
    assert_eq!(two["start_offset"], "7 mm");
    assert_eq!(two["distance"], "4 mm");
    assert_eq!(two["distance2"], "1.5 mm");

    let to = json!({"termination": {"kind": "to_plane", "plane": plane(12.0)}});
    let ended = extent(start, one_sided(to), true);
    assert_eq!(ended["start_offset"], "7 mm");
    assert_eq!(ended["distance"], "5 mm");
}

#[test]
fn two_ends_on_one_side_of_a_face_are_a_slab_measured_from_it() {
    let sides = json!({"kind": "two_sided", "first": blind(8.0), "second": blind(-3.0)});
    for (forward, start) in [(true, "10 mm"), (false, "-1 mm")] {
        // From 3 to 8 mm along the travel from the face at 7 mm.
        let extent = extent(from_face(0.0), sides.clone(), forward);
        assert_eq!(extent["start_offset"], start);
        assert_eq!(extent["distance"], "5 mm");
        assert_eq!(extent["direction"], "positive");
    }
}

#[test]
fn a_start_plane_needs_no_note_of_a_lost_face() {
    let start = json!({"kind": "from_plane", "plane": plane(7.0)});
    let mut out = mapped(
        &model(plane(7.0), plane(7.0)),
        start,
        one_sided(blind(4.0)),
        true,
    )
    .unwrap();
    assert!(!take_note(&mut out));
    assert_eq!(out["extent"]["start_offset"], "7 mm");
}

#[test]
fn a_curved_start_is_refused_by_its_surface_kind() {
    let axis = json!({"x": 0.0, "y": 0.0, "z": 1.0});
    for kind in ["cylinder", "cone", "sphere", "torus", "nurbs"] {
        let surface = json!({"kind": kind, "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
            "axis": axis, "radius": 3.0});
        for offset in [0.0, 2.0] {
            let why = mapped(
                &model(surface.clone(), plane(7.0)),
                from_face(offset),
                one_sided(blind(4.0)),
                true,
            )
            .unwrap_err();
            assert!(why.contains(&format!("curved ({kind})")), "{why}");
        }
    }
}

#[test]
fn a_slanted_start_without_a_pick_is_refused_as_a_slanted_plane() {
    for offset in [0.0, 2.0] {
        let why = mapped(
            &model(tilted(7.0, [0.0, 0.6, 0.8]), plane(7.0)),
            from_face(offset),
            one_sided(blind(4.0)),
            true,
        )
        .unwrap_err();
        assert!(why.contains("flat (plane) face"), "{why}");
    }
}

#[test]
fn several_faces_start_only_on_one_common_plane() {
    let mut start = from_face(0.0);
    start["face"]["value"]["faces"] = json!([LEFT, RIGHT]);
    let same = extent(start.clone(), one_sided(blind(4.0)), true);
    assert_eq!(same["start_offset"], "7 mm");
    let apart = model(plane(7.0), plane(8.0));
    assert!(mapped(&apart, start, one_sided(blind(4.0)), true).is_err());
}

#[test]
fn a_taper_from_a_displaced_start_still_needs_a_stored_result() {
    let mut side = blind(4.0);
    side["draft"] = json!(0.1);
    let why = mapped(
        &model(plane(7.0), plane(7.0)),
        from_face(0.0),
        one_sided(side),
        true,
    )
    .unwrap_err();
    assert!(why.contains("checkpoint"), "{why}");
}

#[test]
fn an_offset_parameter_stays_only_for_a_face_on_the_sketch() {
    let definition = |z: f64, forward: bool| {
        let model = model(plane(z), plane(z));
        let ctx = Context::testing(&model);
        let entities = model["sketch_entities"].as_array().unwrap();
        let frame = ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let (_, sketch) =
            super::super::super::sketch::synthesized(1, "Base", frame, entities).unwrap();
        let mut start = from_face(0.0);
        start["parameter"] = json!("lift");
        start["parameter_negated"] = json!(false);
        let definition = json!({"start": start, "extent": one_sided(blind(4.0))});
        level(
            &json!({"id": FEATURE}),
            &definition,
            &sketch,
            1,
            forward,
            &[],
            &ctx,
        )
        .unwrap()
        .unwrap()
        .definition["start"]
            .clone()
    };
    for forward in [true, false] {
        let on = definition(0.0, forward);
        assert_eq!(on["parameter"], "lift");
        // The parameter runs along the travel and the height along the normal.
        assert_eq!(on["parameter_negated"], !forward);
        assert!(definition(7.0, forward).get("parameter").is_none());
    }
}
