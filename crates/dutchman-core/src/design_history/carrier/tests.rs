use super::super::tests::{
    blind, design_only, extrude, feature, feature_id, native, new_body, square_sketch, xyz,
};
use super::*;
use crate::Report;

fn plane(origin: [f64; 3], normal: [f64; 3]) -> Value {
    json!({"kind": "plane", "origin": xyz(origin), "normal": xyz(normal),
        "u_axis": xyz([normal[1], normal[2], normal[0]])})
}

fn pick(surface: &Value) -> Value {
    json!({"target": {"kind": "native"}, "witness": {"curves": [], "surface": surface}})
}

fn selection(picks: &[Value]) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
}

fn top() -> Value {
    plane([0.0, 0.0, 5.0], [0.0, 0.0, 1.0])
}

fn wall() -> Value {
    plane([10.0, 0.0, 0.0], [1.0, 0.0, 0.0])
}

/// The rows the writer reads for these planes.
fn carried(planes: &[Value]) -> Value {
    let rows: Vec<Value> = planes
        .iter()
        .map(|p| json!({"plane": {"origin": p["origin"], "normal": p["normal"]}}))
        .collect();
    json!({"kind": "carrier_face", "value": {"faces": rows}})
}

fn millimeters(value: f64) -> Value {
    json!({"kind": "literal", "value": value})
}

fn offset(faces: &Value) -> Value {
    json!({"kind": "offset", "value": {"sets": [{"faces": faces, "distance": millimeters(2.0)}],
        "result": {"kind": "move"}}})
}

/// The definition row of `operation`, the step after a block, in a design without evaluations or
/// (`stored`) in one that holds a state its picks are not found in.
fn projected(operation: Value, stored: bool) -> Value {
    let ir = design_only(
        vec![
            feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
            feature(2, "Step", native("test:synthetic")),
        ],
        vec![square_sketch(1, 1)],
        None,
    );
    let ir = if stored {
        let mut wire = serde_json::to_value(&ir).unwrap();
        wire["design"]["evaluations"] = json!([{
            "id": "test:design:evaluation#before", "scope": wire["design"]["scopes"][0]["definition"],
            "status": "current",
            "of": {"kind": "state", "value": {"kind": "after",
                "value": {"kind": "feature", "value": feature_id(1)}}},
            "content": {"base": {"kind": "empty"}, "delta": {"records": wire["geometry"],
                "removed": [], "names": [], "owners": {}, "members": {}, "instance_bodies": [],
                "poses": []}}}]);
        crate::ir_wire::from_value(wire).unwrap()
    } else {
        ir
    };
    let mut design = serde_json::to_value(&ir.design).unwrap();
    design["features"][1]["definition"]["operation"] = operation;
    let (rows, _) = super::super::project_design(&ir, &design, &mut Report::default()).unwrap();
    rows["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == feature_id(2))
        .unwrap()["definition"]["value"]
        .clone()
}

fn reason(row: &Value) -> &str {
    row["value"]["projection_reason"].as_str().unwrap_or("")
}

#[test]
fn face_steps_without_evaluations_hand_on_the_planes_of_their_picks() {
    let two = selection(&[pick(&top()), pick(&wall())]);
    let expected = carried(&[top(), wall()]);

    let row = projected(offset(&two), false);
    assert_eq!(row["kind"], "move_face", "{row}");
    assert_eq!(row["value"]["faces"], expected);
    assert_eq!(row["value"]["motion"]["distance"], 2.0);

    let delete =
        json!({"kind": "delete_faces", "value": {"faces": two, "heal": {"kind": "extend"}}});
    let row = projected(delete, false);
    assert_eq!(row["kind"], "delete_face", "{row}");
    assert_eq!(row["value"]["faces"], expected);

    let moved = json!({"kind": "move_faces", "value": {"faces": selection(&[pick(&top())]),
        "transformation": {"steps": [{"kind": "translate", "value": {
            "direction": {"resolved": [0, 1, 0]}, "distance": millimeters(7.0)}}]}}});
    let row = projected(moved, false);
    assert_eq!(row["kind"], "move_face", "{row}");
    assert_eq!(row["value"]["faces"], carried(&[top()]));

    let shell = json!({"kind": "shell", "value": {"removed": selection(&[pick(&top())]),
        "thickness": {"kind": "one_side", "value": {"value": millimeters(1.0),
            "side": {"kind": "inside"}}}, "faces": []}});
    let row = projected(shell, false);
    assert_eq!(row["kind"], "shell", "{row}");
    assert_eq!(row["value"]["removed_faces"], carried(&[top()]));

    let mut raised = extrude(1, Some(blind(3.0)), new_body());
    raised["value"]["profile"] = selection(&[pick(&top())]);
    let row = projected(raised, false);
    assert_eq!(row["kind"], "extrude", "{row}");
    assert_eq!(
        row["value"]["profile"],
        json!({"kind": "planar", "value": carried(&[top()])})
    );
}

#[test]
fn a_design_with_states_keeps_its_refusal_for_a_pick_they_do_not_resolve() {
    let faces = selection(&[pick(&top())]);
    let row = projected(offset(&faces), true);
    assert_eq!(row["kind"], "native", "{row}");
    assert!(!reason(&row).is_empty(), "{row}");
    let delete =
        json!({"kind": "delete_faces", "value": {"faces": faces, "heal": {"kind": "extend"}}});
    let row = projected(delete, true);
    assert_eq!(row["kind"], "native", "{row}");
    let moved = json!({"kind": "move_faces", "value": {"faces": faces,
        "transformation": {"steps": [{"kind": "translate", "value": {
            "direction": {"resolved": [0, 1, 0]}, "distance": millimeters(7.0)}}]}}});
    let row = projected(moved, true);
    assert_eq!(row["kind"], "native", "{row}");
    let shell = json!({"kind": "shell", "value": {"removed": faces,
        "thickness": {"kind": "one_side", "value": {"value": millimeters(1.0),
            "side": {"kind": "inside"}}}, "faces": []}});
    let row = projected(shell, true);
    assert_eq!(row["kind"], "native", "{row}");
    let mut raised = extrude(1, Some(blind(3.0)), new_body());
    raised["value"]["profile"] = faces;
    let row = projected(raised, true);
    assert!(reason(&row).starts_with("its profile target"), "{row}");
}

#[test]
fn picks_that_state_no_usable_plane_keep_or_name_their_refusal() {
    let bare = json!({"target": {"kind": "native"}});
    let row = projected(offset(&selection(&[pick(&wall()), bare])), false);
    // An offset keeps its type and says why its faces are unread; the writer refuses it.
    assert_eq!(row["kind"], "move_face", "{row}");
    assert_eq!(row["value"]["faces"]["kind"], "unresolved", "{row}");
    assert_eq!(
        row["value"]["faces"]["value"]["reason"],
        "its dress-up input state is missing"
    );
    let round = json!({"kind": "cylinder", "origin": xyz([0.0; 3]), "axis": xyz([0.0, 0.0, 1.0]),
        "ref_direction": xyz([1.0, 0.0, 0.0]), "radius": 2.0});
    let row = projected(offset(&selection(&[pick(&round)])), false);
    assert!(reason(&row).contains("only a curved surface"), "{row}");
    let shell = json!({"kind": "shell", "value": {"removed": selection(&[pick(&top())]),
        "bodies": selection(&[pick(&top())]),
        "thickness": {"kind": "one_side", "value": {"value": millimeters(1.0),
            "side": {"kind": "inside"}}}, "faces": []}});
    let row = projected(shell, false);
    assert_eq!(row["kind"], "native", "{row}");
    let draft = json!({"kind": "draft", "value": {"sets": [{"faces": selection(&[pick(&wall())]),
        "angle": {"kind": "one", "value": millimeters(0.1)}}],
        "neutral": {"inputs": []}, "pull": {"inputs": []}}});
    let row = projected(draft, false);
    assert_eq!(row["kind"], "native", "{row}");
    assert!(reason(&row).contains("its own input topology"), "{row}");
    let mut two = extrude(1, Some(blind(3.0)), new_body());
    two["value"]["profile"] = selection(&[pick(&top()), pick(&wall())]);
    let row = projected(two, false);
    assert!(reason(&row).contains("several faces"), "{row}");
}

#[test]
fn stated_curves_sides_and_producers_are_kept() {
    let line = json!({"kind": "line", "origin": xyz([0.0, 0.0, 5.0]),
        "direction": xyz([1.0, 0.0, 0.0])});
    let mut stated = pick(&top());
    stated["witness"]["curves"] = json!([line]);
    stated["witness"]["direction"] = xyz([0.0, 0.0, 1.0]);
    stated["target"] = json!({"kind": "entity", "value": {"kind": "generated", "value": {
        "kind": "face", "feature": feature_id(1)}}});
    let row = faces(&selection(std::slice::from_ref(&stated)))
        .unwrap()
        .unwrap();
    let face = &row["value"]["faces"][0];
    assert_eq!(face["curves"], json!([line]));
    assert_eq!(face["side"], xyz([0.0, 0.0, 1.0]));
    assert_eq!(face["feature"], feature_id(1));

    assert!(face.get("partial_boundary").is_none(), "{face}");

    // A spline or another curve is left out, and the pick keeps the rest.
    for (curves, kept) in [
        (
            json!([line, {"kind": "nurbs"}, {"kind": "ellipse"}]),
            Some(json!([line])),
        ),
        (json!([{"kind": "nurbs"}]), None),
    ] {
        let mut curved = stated.clone();
        curved["witness"]["curves"] = curves;
        let row = faces(&selection(&[curved])).unwrap().unwrap();
        let face = &row["value"]["faces"][0];
        assert_eq!(face.get("curves"), kept.as_ref(), "{face}");
        assert_eq!(face["partial_boundary"], true, "{face}");
        assert_eq!(face["side"], xyz([0.0, 0.0, 1.0]), "{face}");
    }
    let mut broken = stated.clone();
    broken["witness"]["curves"] = json!({"kind": "line"});
    assert!(faces(&selection(&[broken])).unwrap().is_err());
    let mut pointed = stated.clone();
    pointed["witness"]["point"] = xyz([1.0, 1.0, 5.0]);
    assert!(faces(&selection(&[pointed])).unwrap().is_err());

    // A part of a face, a face elsewhere, a region of a sketch, and another state are not this.
    for (key, value) in [("context", json!({})), ("domain", json!({"kind": "whole"}))] {
        let mut other = stated.clone();
        other[key] = value;
        assert!(faces(&selection(&[other])).is_none());
    }
    let mut region = pick(&top());
    region["target"]["value"] = json!({"within": {"kind": "sketch", "value": "sketch"}});
    assert!(faces(&selection(&[region])).is_none());
    let mut result = selection(&[stated]);
    result["at"]["kind"] = json!("result");
    assert!(faces(&result).is_none());
}
