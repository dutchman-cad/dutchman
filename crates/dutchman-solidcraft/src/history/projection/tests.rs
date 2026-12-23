//! Linking projected geometry on made-up replays; no SolidCraft runs here.

use dutchman_core::Report;
use serde_json::{json, Value};

use super::super::sketch::Builder;
use super::super::{History, Mapping, Replayed};
use super::{bind, face_names, hold, moved, place_role, Edge, Item, Pending, Saved, Source};
use crate::verify::{Replay, ReplayedCircle, ReplayedEdge};

/// A sketch 10 mm up on the plate `bodies` gives.
const FRAME: [[f64; 3]; 4] = [
    [0.0, 0.0, 10.0],
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
];

fn edge(name: &str, start: [f64; 3], end: [f64; 3]) -> ReplayedEdge {
    let mid = [0, 1, 2].map(|i| (start[i] + end[i]) / 2.0);
    let length = (0..3)
        .map(|i| (end[i] - start[i]).powi(2))
        .sum::<f64>()
        .sqrt();
    ReplayedEdge {
        start,
        end,
        mid,
        length,
        name: name.to_owned(),
        index: None,
        circle: None,
    }
}

/// The three edges at the far right corner of a 40 x 30 x 10 plate, and a hole of radius 6.
fn plate() -> Vec<ReplayedEdge> {
    let mut rim = edge("F2:side:c1|F2:top", [16.0, 10.0, 10.0], [16.0, 10.0, 10.0]);
    rim.length = std::f64::consts::TAU * 6.0;
    rim.circle = Some(ReplayedCircle {
        center: [10.0, 10.0, 10.0],
        axis: [0.0, 0.0, -1.0],
        radius: 6.0,
        length: rim.length,
        whole: true,
    });
    vec![
        edge("F2:side:l2|F2:top", [40.0, 30.0, 10.0], [40.0, 0.0, 10.0]),
        edge("F2:side:l3|F2:top", [40.0, 30.0, 10.0], [0.0, 30.0, 10.0]),
        edge(
            "F2:side:l2|F2:side:l3",
            [40.0, 30.0, 0.0],
            [40.0, 30.0, 10.0],
        ),
        rim,
    ]
}

fn replayed(edges: Vec<ReplayedEdge>) -> Replayed {
    Ok(vec![Ok(Replay {
        bodies: vec![("Body 1".to_owned(), edges)],
        faces: Vec::new(),
    })])
}

fn right_edge() -> Source {
    Source::Edge(Box::new(Edge {
        start: [40.0, 0.0, 10.0],
        end: [40.0, 30.0, 10.0],
        middle: [40.0, 15.0, 10.0],
        straight: true,
        circle: None,
    }))
}

fn rim() -> Source {
    Source::Edge(Box::new(Edge {
        start: [4.0, 10.0, 10.0],
        end: [4.0, 10.0, 10.0],
        middle: [16.0, 10.0, 10.0],
        straight: false,
        circle: Some(([10.0, 10.0, 10.0], [0.0, 0.0, 1.0], 6.0)),
    }))
}

fn line(source: Source) -> Item {
    Item {
        name: "Pad.Edge7".to_owned(),
        curve: Some(0),
        points: vec![1, 2],
        saved: Saved::Line([40.0, 0.0], [40.0, 30.0]),
        source,
    }
}

/// A plate, and a sketch on it whose curve and points are those of `item`.
fn mapping(item: Item, unsupported: Option<&'static str>) -> Mapping {
    let curve = match item.saved {
        Saved::Circle(_, r) => json!({"id": "c1", "type": "circle", "c": 1, "r": r, "fixed": true}),
        _ => json!({"id": "l1", "type": "line", "a": 1, "b": 2}),
    };
    Mapping {
        notes: Report::default(),
        result: Ok(History {
            features: vec![
                json!({"id": 1, "type": "sketch"}),
                json!({"id": 2, "type": "extrude"}),
                json!({"id": 3, "type": "sketch", "sketch": {
                    "points": [
                        {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                        {"id": "p1", "pos": [40.0, 0.0], "fixed": true},
                        {"id": "p2", "pos": [40.0, 30.0], "fixed": true},
                    ],
                    "curves": [curve],
                    "constraints": [],
                }}),
            ],
            projections: vec![Pending {
                sketch: 3,
                subject: "sketch \"Holes\"".to_owned(),
                frame: FRAME,
                unsupported,
                items: vec![item],
            }],
            ..History::default()
        }),
        features: Vec::new(),
        references: History::default(),
        keep_sketches: false,
    }
}

fn sketch(mapping: &Mapping) -> &Value {
    &mapping.result.as_ref().unwrap().features[2]["sketch"]
}

/// The one note, which must say `why`; the geometry must not be linked.
fn held(mapping: &Mapping, code: &str, why: &str) {
    assert!(
        sketch(mapping).get("links").is_none(),
        "{}",
        sketch(mapping)
    );
    let [loss] = mapping.notes.losses() else {
        panic!("one note expected: {:?}", mapping.notes.losses());
    };
    assert_eq!(loss.code.as_deref(), Some(code));
    assert!(loss.detail.contains("Pad.Edge7"), "{}", loss.detail);
    assert!(loss.detail.contains(why), "{}", loss.detail);
}

#[test]
fn a_straight_edge_is_linked_by_its_name_and_followed() {
    let mut mapping = mapping(line(right_edge()), None);
    bind(&mut mapping, |_, after, circles| {
        assert_eq!(after, [2]);
        assert!(!circles);
        replayed(plate())
    });
    assert!(mapping.notes.losses().is_empty());
    let sketch = sketch(&mapping);
    assert_eq!(
        sketch["links"],
        json!([{"id": "j1", "kind": "project", "edge_name": "F2:side:l2|F2:top",
            "source": {"type": "edge", "at": [40.0, 15.0, 10.0], "body": "Body 1"}}])
    );
    assert_eq!(sketch["curves"][0]["link"], "j1");
    assert_eq!(sketch["points"][1]["link"], "j1");
    assert_eq!(sketch["points"][2]["link"], "j1");
    assert_eq!(sketch["points"][2]["fixed"], true);
    assert!(sketch["points"][0].get("link").is_none());
}

#[test]
fn a_full_circle_is_linked_wherever_its_seam_is() {
    let circle = |radius| Item {
        name: "Pad.Edge7".to_owned(),
        curve: Some(0),
        points: vec![1],
        saved: Saved::Circle([10.0, 10.0], radius),
        source: rim(),
    };
    let mut linked = mapping(circle(6.0), None);
    bind(&mut linked, |_, _, circles| {
        assert!(circles);
        replayed(plate())
    });
    assert_eq!(
        sketch(&linked)["links"][0]["edge_name"],
        "F2:side:c1|F2:top"
    );
    assert!(sketch(&linked)["curves"][0].get("fixed").is_none());

    // The curve the source saved is not what the edge projects to: nothing is replayed.
    let mut other = mapping(circle(5.0), None);
    bind(&mut other, |_, _, _| panic!("nothing to look for"));
    held(&other, super::HELD, "does not give the saved curve");
}

#[test]
fn a_corner_is_linked_by_the_faces_that_meet_there() {
    let item = Item {
        name: "Pad.Edge7".to_owned(),
        curve: None,
        points: vec![2],
        saved: Saved::Point([40.0, 30.0]),
        source: Source::Vertex([40.0, 30.0, 10.0]),
    };
    let mut mapping = mapping(item, None);
    bind(&mut mapping, |_, _, _| replayed(plate()));
    let link = &sketch(&mapping)["links"][0];
    assert_eq!(link["vertex_name"], "F2:side:l2|F2:side:l3|F2:top");
    assert_eq!(link["source"]["type"], "vertex");
    assert!(link.get("edge_name").is_none());
}

#[test]
fn geometry_that_finds_no_one_edge_stays_held_and_is_named() {
    let mut gone = mapping(line(right_edge()), None);
    bind(&mut gone, |_, _, _| replayed(plate().split_off(1)));
    held(&gone, super::HELD, "no edge of the model at this step");

    let mut twice = mapping(line(right_edge()), None);
    bind(&mut twice, |_, _, _| {
        let mut edges = plate();
        edges.push(edges[0].clone());
        replayed(edges)
    });
    held(&twice, super::HELD, "more than one edge");

    let mut unplayed = mapping(line(right_edge()), None);
    bind(
        &mut unplayed,
        |_, _, _| Err("no SolidCraft here".to_owned()),
    );
    held(&unplayed, super::HELD, "no SolidCraft here");

    let mut old = mapping(line(right_edge()), Some("needs a newer SolidCraft"));
    bind(&mut old, |_, _, _| panic!("nothing to look for"));
    held(&old, super::HELD, "needs a newer SolidCraft");
}

#[test]
fn a_broken_reference_is_named_and_keeps_its_place() {
    let source = Source::read(&json!({"link": "broken"}));
    let mut mapping = mapping(line(source), None);
    bind(&mut mapping, |_, _, _| panic!("nothing to look for"));
    held(&mapping, super::BROKEN, "broken in the source file");
}

#[test]
fn a_source_keeps_the_readers_reason() {
    let reason = |external: Value| match Source::read(&external) {
        Source::Unknown(reason) => reason,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        reason(json!({"link": "current", "reason": "it says why"})),
        "it says why"
    );
    assert!(reason(json!({"link": "locked"})).contains("frozen"));
    assert!(reason(json!({"link": "current"})).contains("does not say which"));
}

#[test]
fn face_names_split_outside_brackets_only() {
    assert_eq!(
        face_names("F2:top|F3:blend(F2:side:l2|F2:side:l3)"),
        Some(vec!["F2:top", "F3:blend(F2:side:l2|F2:side:l3)"])
    );
    assert_eq!(
        face_names("F2:side:l2|F2:top#[F2:side:l1,F4:side:l1]"),
        Some(vec!["F2:side:l2", "F2:top#[F2:side:l1,F4:side:l1]"])
    );
    assert_eq!(face_names("F2:side:l2|F2:top#2"), None);
    assert_eq!(face_names(""), None);
}

#[test]
fn links_follow_a_moved_and_renamed_history() {
    assert_eq!(
        moved("F2:top|F13:blend(F2:side:l2|F2:side:F3)", 10),
        "F12:top|F23:blend(F12:side:l2|F12:side:F3)"
    );
    let mut mapping = mapping(line(right_edge()), None);
    bind(&mut mapping, |_, _, _| replayed(plate()));
    let history = mapping.result.as_mut().unwrap();
    history.features[1]["body_names"] = json!(["Body 1"]);
    history.relocate(10, 2, "Part", &mut Default::default());
    let mut taken = ["Body 1".to_owned()].into_iter().collect();
    history.rename_bodies("Second", &mut taken);
    let link = &history.features[2]["sketch"]["links"][0];
    assert_eq!(link["edge_name"], "F12:side:l2|F12:top");
    assert_eq!(link["source"]["body"], "Body 1 (Second)");
}

#[test]
fn held_curves_share_the_points_of_their_ends() {
    let curve = json!({"id": "x", "construction": true, "external": {"link": "current"},
        "geometry": {"kind": "circle", "center": {"u": 5.0, "v": 5.0}, "radius": 2.0}});
    let center = json!({"id": "x.c", "external": {"of": "x", "role": "center"},
        "geometry": {"kind": "point", "position": {"u": 5.0, "v": 5.0}}});
    let mut builder = Builder::default();
    let mut report = Report::default();
    builder.entity(&curve, &mut report).unwrap();
    assert!(!place_role(&curve, &mut builder));
    assert!(place_role(&center, &mut builder));
    // The origin and the one center.
    assert_eq!(builder.positions.len(), 2);
    let points = hold(&[&curve, &center], &mut builder);
    assert_eq!(points.into_iter().collect::<Vec<_>>(), [1]);
    assert_eq!(builder.curve_json(0).unwrap()["fixed"], true);
}
