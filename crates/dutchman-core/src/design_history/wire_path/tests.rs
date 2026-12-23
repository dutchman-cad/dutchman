//! Synthetic edge witnesses: a unit-style chain of a line and a quarter arc, and each refusal.

use serde_json::{json, Value};

use super::super::json::xyz;
use super::{edges, owner, stored};

fn pick(witness: Value) -> Value {
    json!({"target": {"kind": "native", "value": {"within": {"kind": "feature", "value": "curve"}}},
        "witness": witness})
}

fn selection(picks: Vec<Value>) -> Value {
    json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
}

fn line(a: [f64; 3], b: [f64; 3]) -> Value {
    pick(json!({"endpoints": [xyz(a), xyz(b)], "curves": []}))
}

/// The arc of radius 5 about (10, 0, 5) in the plane of x and z, from `a` to `b`.
fn arc(a: [f64; 3], b: [f64; 3]) -> Value {
    pick(
        json!({"endpoints": [xyz(a), xyz(b)], "curves": [{"kind": "circle",
        "center": xyz([10.0, 0.0, 5.0]), "axis": xyz([0.0, -1.0, 0.0]),
        "ref_direction": xyz([1.0, 0.0, 0.0]), "radius": 5.0}]}),
    )
}

fn rows(selection: &Value) -> Vec<Value> {
    let path = edges(selection).unwrap();
    assert_eq!(path["kind"], "wire_edges");
    path["value"]["edges"].as_array().unwrap().clone()
}

fn refusal(picks: Vec<Value>) -> String {
    edges(&selection(picks)).unwrap_err()
}

#[test]
fn a_line_and_an_arc_that_meet_are_one_path() {
    // The arc starts below its center and turns a quarter to the side of it.
    let rows = rows(&selection(vec![
        line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
        arc([10.0, 0.0, 0.0], [15.0, 0.0, 5.0]),
    ]));
    assert_eq!(rows[0]["kind"], "line");
    assert_eq!(rows[0]["end"], xyz([10.0, 0.0, 0.0]));
    assert_eq!(rows[1]["kind"], "arc");
    assert_eq!(rows[1]["reference_direction"], xyz([0.0, 0.0, -1.0]));
    let end = rows[1]["end_angle"].as_f64().unwrap();
    assert!((end - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{end}");
}

#[test]
fn the_ends_of_an_arc_in_the_other_order_take_the_rest_of_the_circle() {
    let rows = rows(&selection(vec![arc([15.0, 0.0, 5.0], [10.0, 0.0, 0.0])]));
    let end = rows[0]["end_angle"].as_f64().unwrap();
    assert!(
        (end - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-12,
        "{end}"
    );
}

#[test]
fn a_full_circle_is_a_path_only_alone() {
    let circle = pick(
        json!({"curves": [{"kind": "circle", "center": xyz([0.0; 3]),
        "axis": xyz([0.0, 0.0, 1.0]), "ref_direction": xyz([1.0, 0.0, 0.0]), "radius": 2.0}]}),
    );
    assert_eq!(rows(&selection(vec![circle.clone()]))[0]["kind"], "circle");
    let joined = line([2.0, 0.0, 0.0], [4.0, 0.0, 0.0]);
    assert!(refusal(vec![circle, joined]).contains("full circle"));
}

#[test]
fn a_branch_or_a_gap_is_not_one_chain() {
    let first = line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let second = line([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]);
    let branch = line([1.0, 0.0, 0.0], [1.0, 0.0, 1.0]);
    let apart = line([5.0, 0.0, 0.0], [6.0, 0.0, 0.0]);
    assert!(edges(&selection(vec![second.clone(), first.clone()])).is_ok());
    assert!(refusal(vec![first.clone(), second.clone(), branch]).contains("one unbranched chain"));
    assert!(refusal(vec![first, second, apart]).contains("one unbranched chain"));
}

#[test]
fn an_edge_without_line_or_arc_geometry_is_refused() {
    let spline = pick(json!({"curves": [{"kind": "nurbs"}]}));
    assert!(refusal(vec![spline]).contains("neither a line nor a circular arc"));
    let bare = json!({"target": {"kind": "native",
        "value": {"within": {"kind": "feature", "value": "curve"}}}});
    assert!(refusal(vec![bare]).contains("no stated line"));
    assert!(refusal(vec![line([0.0; 3], [0.0; 3])]).contains("no length"));
    assert!(refusal(vec![arc([0.0; 3], [15.0, 0.0, 5.0])]).contains("not on its circle"));
}

#[test]
fn only_picks_within_one_feature_name_an_owner() {
    let edge = line([0.0; 3], [1.0, 0.0, 0.0]);
    assert_eq!(owner(&selection(vec![edge.clone()])), Some("curve"));
    let mut other = edge.clone();
    other["target"]["value"]["within"]["value"] = json!("another");
    assert_eq!(owner(&selection(vec![edge.clone(), other])), None);
    let unscoped = json!({"target": {"kind": "native", "value": {}}});
    assert_eq!(owner(&selection(vec![edge, unscoped])), None);
}

/// A stored straight edge from `a` to `b` with the native name `name`.
fn stored_edge(name: i64, a: [f64; 3], b: [f64; 3]) -> Value {
    let middle = [0, 1, 2].map(|axis| f64::midpoint(a[axis], b[axis]));
    json!({"target": {"kind": "native", "value": {}},
        "native": {"codec": "inventor", "value": {"kind": "integers", "value": [name]}},
        "witness": {"point": xyz(middle), "endpoints": [xyz(a), xyz(b)], "curves": []}})
}

fn group(picks: Vec<Value>) -> Value {
    let mut selection = selection(picks);
    selection["native"] = json!(["test:record#1"]);
    selection
}

/// Two edges that meet at a corner.
fn corner() -> Vec<Value> {
    vec![
        stored_edge(1, [0.0; 3], [8.0, 0.0, 0.0]),
        stored_edge(2, [8.0, 0.0, 0.0], [8.0, 6.0, 3.0]),
    ]
}

fn stored_refusal(picks: Vec<Value>) -> String {
    stored(&group(picks)).unwrap().unwrap_err()
}

#[test]
fn a_group_of_stored_straight_edges_becomes_fixed_lines_in_order() {
    let selection = group(corner());
    let _: cadmpeg_ir::design::selection::OrderedSelection =
        serde_json::from_value(selection.clone()).unwrap();
    let path = stored(&selection).unwrap().unwrap();
    assert_eq!(path["kind"], "wire_edges");
    assert_eq!(path["value"]["stored"], true);
    assert_eq!(
        path["value"]["edges"],
        json!([
            {"kind": "line", "start": xyz([0.0; 3]), "end": xyz([8.0, 0.0, 0.0])},
            {"kind": "line", "start": xyz([8.0, 0.0, 0.0]), "end": xyz([8.0, 6.0, 3.0])},
        ])
    );
    // A closed chain meets at every joint as well.
    let mut closed = corner();
    closed.push(stored_edge(3, [8.0, 6.0, 3.0], [0.0; 3]));
    assert!(stored(&group(closed)).unwrap().is_ok());
}

#[test]
fn a_stored_chain_that_is_not_proven_names_the_condition() {
    let mut apart = corner();
    apart[1] = stored_edge(2, [9.0, 0.0, 0.0], [9.0, 6.0, 0.0]);
    assert!(stored_refusal(apart).contains("one unbranched chain"));
    let mut branch = corner();
    branch.push(stored_edge(3, [8.0, 0.0, 0.0], [8.0, 0.0, 5.0]));
    assert!(stored_refusal(branch).contains("one unbranched chain"));
    let mut swapped = corner();
    swapped.reverse();
    assert!(stored_refusal(swapped).contains("end to end in their stored order"));
    let mut turned = corner();
    turned[1] = stored_edge(2, [8.0, 6.0, 3.0], [8.0, 0.0, 0.0]);
    assert!(stored_refusal(turned).contains("end to end in their stored order"));
    let mut bowed = corner();
    bowed[0]["witness"]["point"] = xyz([4.0, 1.0, 0.0]);
    assert!(stored_refusal(bowed).contains("not proven to be a straight line"));
    let mut no_middle = corner();
    no_middle[0]["witness"]
        .as_object_mut()
        .unwrap()
        .remove("point");
    assert!(stored_refusal(no_middle).contains("not proven to be a straight line"));
    let mut circle = stored_edge(1, [0.0; 3], [1.0, 0.0, 0.0]);
    circle["witness"] = json!({"curves": [{"kind": "circle", "center": xyz([0.0; 3]),
        "axis": xyz([0.0, 0.0, 1.0]), "ref_direction": xyz([1.0, 0.0, 0.0]), "radius": 2.0}]});
    assert!(stored_refusal(vec![circle]).contains("not proven to be a straight line"));
    let mut unread = corner();
    unread[1].as_object_mut().unwrap().remove("witness");
    assert!(stored_refusal(unread).contains("no stated line"));
}

#[test]
fn only_a_named_inventor_group_is_read_as_stored_edges() {
    assert!(stored(&selection(corner())).is_none());
    let mut other = corner();
    other[1]["native"]["codec"] = json!("test");
    assert!(stored(&group(other)).is_none());
    let mut resolved = corner();
    resolved[0]["resolved"] = json!([{"kind": "edge", "value": "test:brep:edge#1"}]);
    assert!(stored(&group(resolved)).is_none());
    let mut unread = group(corner());
    unread["picks"] = json!({"kind": "unread"});
    assert!(stored(&unread).is_none());
}
