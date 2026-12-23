//! Linking projected geometry on made-up replays; no SolidCraft runs here.

use dutchman_core::Report;
use serde_json::{json, Value};

use super::super::sketch::Builder;
use super::super::{shorten, History, Mapping, Replayed};
use super::{
    bind, face_names, hold, moved, place_role, unbound, Edge, Item, Pending, Saved, Source, BROKEN,
    HELD,
};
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
        defining: false,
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
        defining: false,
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
        defining: false,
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
    held(&mapping, super::BROKEN, "missing in the source file");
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
    let held = hold(&[&curve, &center], &mut builder, &mut Vec::new());
    assert_eq!(held.points.into_iter().collect::<Vec<_>>(), [1]);
    assert_eq!(builder.curve_json(0).unwrap()["fixed"], true);
}

/// A drawn line from (25, 0) that ends on the start of a defining projected line.
fn step(constraints: &mut Vec<Value>) -> (Builder, super::Held) {
    let line = |id: &str, a: [f64; 2], b: [f64; 2]| {
        json!({"id": id, "construction": false, "geometry": {"kind": "line",
            "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}})
    };
    let drawn = line("d", [25.0, 0.0], [40.0, 0.0]);
    let mut side = line("x", [40.0, 0.0], [40.0, 30.0]);
    side["external"] = json!({"link": "current"});
    let mut builder = Builder::default();
    let mut report = Report::default();
    builder.entity(&drawn, &mut report).unwrap();
    builder.shared_from = builder.positions.len();
    builder.entity(&side, &mut report).unwrap();
    let held = hold(&[&drawn, &side], &mut builder, constraints);
    (builder, held)
}

#[test]
fn a_projected_edge_drawn_onto_without_a_coincidence_stays_joined_and_free() {
    let mut constraints = Vec::new();
    let (builder, held) = step(&mut constraints);
    // The drawn end (point 2) and the projected start (point 3) are made one.
    assert_eq!(
        constraints,
        [json!({"id": "k1", "type": "coincident", "p": 2, "q": 3})]
    );
    assert!(held.untied.contains("x"));
    assert!(held.points.is_empty(), "{:?}", held.points);
    assert_eq!(builder.positions.len(), 5);
}

#[test]
fn a_projected_edge_the_source_ties_is_held() {
    let mut constraints = vec![json!({"id": "k1", "type": "coincident", "p": 2, "q": 3})];
    let (_, held) = step(&mut constraints);
    assert_eq!(constraints.len(), 1);
    assert!(held.untied.is_empty());
    assert_eq!(held.points.into_iter().collect::<Vec<_>>(), [3, 4]);
}

#[test]
fn a_history_cut_before_a_followed_feature_unlinks_the_sketch_and_says_so() {
    let mut mapping = mapping(line(right_edge()), None);
    bind(&mut mapping, |_, _, _| replayed(plate()));
    assert!(sketch(&mapping).get("links").is_some());
    mapping.keep_sketches = true;
    let history = mapping.result.as_mut().unwrap();
    // The extrude the sketch follows is `F2`; the history stops before its source row.
    history.sources = [(1, 0), (2, 2), (3, 3)].into_iter().collect();
    history
        .features
        .insert(1, json!({"id": 9, "type": "extrude"}));
    history.sources.insert(9, 1);
    shorten(&mut mapping, 2, "replay differs".to_owned());
    let history = mapping.result.as_ref().unwrap();
    let sketch = &history.features.last().unwrap()["sketch"];
    assert!(sketch.get("links").is_none(), "{sketch}");
    assert!(sketch["points"]
        .as_array()
        .unwrap()
        .iter()
        .all(|point| point.get("link").is_none() && point["fixed"] == true));
    assert!(sketch["curves"][0].get("link").is_none());
    let losses = mapping.notes.losses();
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(losses[0].code.as_deref(), Some(HELD));
}

#[test]
fn sketches_written_without_a_history_still_name_their_projected_geometry() {
    let mut mapping = mapping(line(right_edge()), None);
    let pending = mapping.result.as_mut().unwrap().projections.clone();
    let mut gone = pending.clone();
    gone[0].items[0].source = Source::Broken;
    let mut report = Report::default();
    unbound(&pending, "no model", &mut report);
    unbound(&gone, "no model", &mut report);
    let codes: Vec<_> = report
        .losses()
        .iter()
        .map(|loss| loss.code.as_deref().unwrap())
        .collect();
    assert_eq!(codes, [HELD, BROKEN]);

    // A history that did not map leaves the sketch beside the imported shape.
    let sketch = json!({"id": 3, "type": "sketch"});
    mapping.references.features = vec![sketch];
    mapping.references.projections = pending;
    mapping.result = Err("no feature maps".to_owned());
    bind(&mut mapping, |_, _, _| panic!("nothing to replay"));
    let losses = mapping.notes.losses();
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].detail.contains("Pad.Edge7"), "{losses:?}");
}

/// The plate's right edge and the side at the far end of it, both part of the profile.
fn corner(far: Source) -> Mapping {
    let mut right = line(right_edge());
    right.defining = true;
    let mut top = line(far);
    top.name = "Pad.Edge8".to_owned();
    top.curve = Some(1);
    top.points = vec![2, 3];
    top.saved = Saved::Line([40.0, 30.0], [0.0, 30.0]);
    top.defining = true;
    let mut mapping = mapping(right, None);
    let history = mapping.result.as_mut().unwrap();
    history.features[2] = json!({"id": 3, "type": "sketch", "sketch": {
        "points": [
            {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
            {"id": "p1", "pos": [40.0, 0.0], "fixed": true},
            {"id": "p2", "pos": [40.0, 30.0], "fixed": true},
            {"id": "p3", "pos": [0.0, 30.0], "fixed": true},
        ],
        "curves": [
            {"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false},
            {"id": "l2", "type": "line", "a": 2, "b": 3, "construction": false},
        ],
        "constraints": [],
    }});
    history.projections[0].items.push(top);
    mapping
}

fn top_edge() -> Source {
    Source::Edge(Box::new(Edge {
        start: [40.0, 30.0, 10.0],
        end: [0.0, 30.0, 10.0],
        middle: [20.0, 30.0, 10.0],
        straight: true,
        circle: None,
    }))
}

#[test]
fn two_defining_edges_that_meet_are_both_linked_or_both_held() {
    let mut both = corner(top_edge());
    bind(&mut both, |_, _, _| replayed(plate()));
    assert_eq!(sketch(&both)["links"].as_array().unwrap().len(), 2);
    assert!(both.notes.losses().is_empty());

    let mut one = corner(Source::Unknown("it says why".to_owned()));
    bind(&mut one, |_, _, _| replayed(plate()));
    assert!(sketch(&one).get("links").is_none(), "{}", sketch(&one));
    let held: Vec<_> = one.notes.losses().iter().map(|loss| &loss.detail).collect();
    assert_eq!(held.len(), 2, "{held:?}");
    assert!(held
        .iter()
        .any(|line| line.contains("Pad.Edge7") && line.contains(super::CORNER)));

    // Cutting the history takes both links, though only one edge's feature goes.
    let mut cut = both.result.unwrap().features.remove(2);
    assert_eq!(super::unlink(&mut cut, |name| name.contains("l3")), 2);
    assert!(cut["sketch"].get("links").is_none(), "{cut}");
}

#[test]
fn a_discarded_history_names_what_its_sketches_had_followed() {
    let mut mapping = mapping(line(right_edge()), None);
    bind(&mut mapping, |_, _, _| replayed(plate()));
    assert!(mapping.notes.losses().is_empty());
    mapping.references.features = vec![json!({"id": 3, "type": "sketch"})];
    let mut report = Report::default();
    super::discarded(&mapping.references, &mut report);
    let [loss] = report.losses() else {
        panic!("one note expected: {:?}", report.losses());
    };
    assert_eq!(loss.code.as_deref(), Some(HELD));
    assert!(loss.detail.contains("Pad.Edge7"), "{}", loss.detail);
}
