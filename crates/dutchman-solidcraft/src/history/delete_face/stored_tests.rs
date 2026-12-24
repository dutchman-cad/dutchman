//! Delete Face from the shapes a design stores before and after the step, through [`map`].

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, TAU};

use super::*;
use crate::testing::{cube, design_feature, designed, native_operation};

type P = [f64; 3];

const X: P = [1.0, 0.0, 0.0];
const Y: P = [0.0, 1.0, 0.0];
const Z: P = [0.0, 0.0, 1.0];
const O: P = [0.0, 0.0, 0.0];
const STEP: &str = "test:design:feature#2";

fn id(arena: &str, key: &str) -> String {
    format!("synthetic:post:{arena}#{key}")
}

fn xyz([x, y, z]: P) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn minus(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length(a: P) -> f64 {
    a.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(a: P) -> P {
    a.map(|c| c / length(a))
}

/// One solid, as the rows of a stored state.
#[derive(Clone, Default)]
struct Solid {
    points: Vec<(&'static str, P)>,
    /// From one point to another: a line, or the circle about a center and an axis, a quarter
    /// of it between two points and all of it from a point to itself.
    edges: Vec<(&'static str, &'static str, Option<(P, P)>)>,
    /// Each face's surface, facing outward, and its loops, counterclockwise from outside: the
    /// points it passes. A loop of one point is a full circle, run backward after a `-`.
    faces: BTreeMap<&'static str, (Value, Vec<Vec<&'static str>>)>,
}

impl Solid {
    fn at(&self, point: &str) -> P {
        self.points
            .iter()
            .find(|(name, _)| *name == point)
            .unwrap()
            .1
    }

    fn edge(&self, from: &str, to: &str) -> (String, &'static str) {
        let has = |a: &str, b: &str| self.edges.iter().any(|(c, d, _)| (*c, *d) == (a, b));
        if has(from, to) {
            (format!("{from}:{to}"), "forward")
        } else {
            assert!(has(to, from), "no edge {from} {to}");
            (format!("{to}:{from}"), "reversed")
        }
    }

    fn records(&self) -> Value {
        let mut rows: BTreeMap<&str, Vec<Value>> = [
            "subds",
            "pcurves",
            "procedural_surfaces",
            "procedural_curves",
        ]
        .into_iter()
        .map(|arena| (arena, Vec::new()))
        .collect();
        let mut push = |arena, row| rows.entry(arena).or_default().push(row);
        let (body, region, shell) = (id("body", "0"), id("region", "0"), id("shell", "0"));
        push("bodies", json!({"id": body, "kind": "solid"}));
        push(
            "regions",
            json!({"id": region, "body": body, "shells": [shell]}),
        );
        push(
            "shells",
            json!({"id": shell, "region": region, "members": []}),
        );
        for (name, at) in &self.points {
            push(
                "points",
                json!({"id": id("point", name), "position": xyz(*at)}),
            );
            push(
                "vertices",
                json!({"id": id("vertex", name), "point": id("point", name)}),
            );
        }
        for (from, to, round) in &self.edges {
            let key = format!("{from}:{to}");
            let (start, end) = (self.at(from), self.at(to));
            let (curve, reach) = match round {
                None => (
                    json!({"kind": "line", "origin": xyz(start),
                        "direction": xyz(unit(minus(end, start)))}),
                    length(minus(end, start)),
                ),
                Some((center, axis)) => {
                    let spoke = minus(start, *center);
                    (
                        json!({"kind": "circle", "center": xyz(*center), "axis": xyz(*axis),
                            "ref_direction": xyz(unit(spoke)), "radius": length(spoke)}),
                        if from == to { TAU } else { FRAC_PI_2 },
                    )
                }
            };
            push(
                "curves",
                json!({"id": id("curve", &key), "geometry": {"kind": "solved", "value": curve}}),
            );
            push(
                "edges",
                json!({"id": id("edge", &key),
                    "carrier": {"curve": id("curve", &key), "param_range": [0.0, reach]},
                    "ends": {"start": id("vertex", from), "end": id("vertex", to)}}),
            );
        }
        for (name, (surface, rings)) in &self.faces {
            push(
                "surfaces",
                json!({"id": id("surface", name), "geometry": {"kind": "solved", "value": surface}}),
            );
            let mut loops = Vec::new();
            for (n, ring) in rings.iter().enumerate() {
                let own = id("loop", &format!("{name}:{n}"));
                let uses: Vec<(String, &str)> = match ring.as_slice() {
                    [one] => match one.strip_prefix('-') {
                        Some(one) => vec![(format!("{one}:{one}"), "reversed")],
                        None => vec![(format!("{one}:{one}"), "forward")],
                    },
                    many => (0..many.len())
                        .map(|i| self.edge(many[i], many[(i + 1) % many.len()]))
                        .collect(),
                };
                let mut coedges = Vec::new();
                for (k, (edge, sense)) in uses.into_iter().enumerate() {
                    let coedge = id("coedge", &format!("{name}:{n}:{k}"));
                    push(
                        "coedges",
                        json!({"id": coedge, "owner_loop": own, "edge": id("edge", &edge),
                            "radial_next": coedge, "sense": sense, "pcurves": []}),
                    );
                    coedges.push(coedge);
                }
                push(
                    "loops",
                    json!({"id": own, "face": id("face", name), "boundary":
                        {"kind": "ring", "coedges": coedges, "vertex_uses": []}}),
                );
                loops.push(own);
            }
            push(
                "faces",
                json!({"id": id("face", name), "shell": shell, "surface": id("surface", name),
                    "sense": "forward", "loops": {"kind": "unspecified", "loops": loops}}),
            );
        }
        json!(rows)
    }
}

fn plane(origin: P, normal: P, u: P) -> Value {
    json!({"kind": "plane", "origin": xyz(origin), "normal": xyz(normal), "u_axis": xyz(u)})
}

fn cylinder(origin: P, axis: P, reference: P, radius: f64) -> Value {
    json!({"kind": "cylinder", "origin": xyz(origin), "axis": xyz(axis),
        "ref_direction": xyz(reference), "radius": radius})
}

/// A round post of radius 5 and height 8, before and after its beveled top edge is deleted.
/// The bevel is `band`: 1 mm wide and high, on `surface`.
fn post(surface: Value) -> [Solid; 2] {
    let floor = plane(O, [0.0, 0.0, -1.0], X);
    let top = plane([0.0, 0.0, 8.0], Z, X);
    let wall = cylinder(O, Z, X, 5.0);
    let rim = |z: f64| Some(([0.0, 0.0, z], Z));
    let after = Solid {
        points: vec![("low", [5.0, 0.0, 0.0]), ("high", [5.0, 0.0, 8.0])],
        edges: vec![("low", "low", rim(0.0)), ("high", "high", rim(8.0))],
        faces: BTreeMap::from([
            ("floor", (floor.clone(), vec![vec!["-low"]])),
            ("wall", (wall.clone(), vec![vec!["low"], vec!["-high"]])),
            ("top", (top.clone(), vec![vec!["high"]])),
        ]),
    };
    let before = Solid {
        points: vec![
            ("low", [5.0, 0.0, 0.0]),
            ("rim", [5.0, 0.0, 7.0]),
            ("lip", [4.0, 0.0, 8.0]),
        ],
        edges: vec![
            ("low", "low", rim(0.0)),
            ("rim", "rim", rim(7.0)),
            ("lip", "lip", rim(8.0)),
        ],
        faces: BTreeMap::from([
            ("floor", (floor, vec![vec!["-low"]])),
            ("wall", (wall, vec![vec!["low"], vec!["-rim"]])),
            ("band", (surface, vec![vec!["rim"], vec!["-lip"]])),
            ("top", (top, vec![vec!["lip"]])),
        ]),
    };
    [before, after]
}

fn bevel() -> Value {
    json!({"kind": "cone", "origin": xyz([0.0, 0.0, 7.0]), "axis": xyz(Z),
        "ref_direction": xyz(X), "radius": 5.0, "ratio": 1.0, "half_angle": -FRAC_PI_4})
}

/// A block 10 mm a side, before and after the three edges and the corner at its far end lose
/// their rounds of radius 2: `round_x` to `round_z`, and `ball`.
fn block() -> [Solid; 2] {
    let m = 10.0;
    let sides = [
        ("x0", plane(O, [-1.0, 0.0, 0.0], Y)),
        ("y0", plane(O, [0.0, -1.0, 0.0], Z)),
        ("z0", plane(O, [0.0, 0.0, -1.0], X)),
        ("x1", plane([m, 0.0, 0.0], X, Y)),
        ("y1", plane([0.0, m, 0.0], Y, Z)),
        ("z1", plane([0.0, 0.0, m], Z, X)),
    ];
    let planes = |rings: [Vec<&'static str>; 6]| -> BTreeMap<&'static str, _> {
        sides
            .iter()
            .zip(rings)
            .map(|((name, surface), ring)| (*name, (surface.clone(), vec![ring])))
            .collect()
    };
    let near = [
        ("o", O),
        ("a", [m, 0.0, 0.0]),
        ("b", [0.0, m, 0.0]),
        ("c", [0.0, 0.0, m]),
    ];
    let mut after = Solid {
        points: near.to_vec(),
        edges: [
            ("o", "a"),
            ("o", "b"),
            ("o", "c"),
            ("a", "ab"),
            ("a", "ac"),
            ("b", "ab"),
            ("b", "bc"),
            ("c", "ac"),
            ("c", "bc"),
            ("ab", "abc"),
            ("ac", "abc"),
            ("bc", "abc"),
        ]
        .map(|(from, to)| (from, to, None))
        .to_vec(),
        faces: planes([
            vec!["o", "c", "bc", "b"],
            vec!["o", "a", "ac", "c"],
            vec!["o", "b", "ab", "a"],
            vec!["a", "ab", "abc", "ac"],
            vec!["b", "bc", "abc", "ab"],
            vec!["c", "ac", "abc", "bc"],
        ]),
    };
    after.points.extend([
        ("ab", [m, m, 0.0]),
        ("ac", [m, 0.0, m]),
        ("bc", [0.0, m, m]),
        ("abc", [m, m, m]),
    ]);

    let mut before = Solid {
        points: near.to_vec(),
        edges: [
            ("o", "a"),
            ("o", "b"),
            ("o", "c"),
            ("a", "ab1"),
            ("a", "ac1"),
            ("b", "ab2"),
            ("b", "bc1"),
            ("c", "ac2"),
            ("c", "bc2"),
            ("ab1", "px"),
            ("ac1", "px"),
            ("ab2", "py"),
            ("bc1", "py"),
            ("ac2", "pz"),
            ("bc2", "pz"),
        ]
        .map(|(from, to)| (from, to, None))
        .to_vec(),
        faces: planes([
            vec!["o", "c", "bc2", "bc1", "b"],
            vec!["o", "a", "ac1", "ac2", "c"],
            vec!["o", "b", "ab2", "ab1", "a"],
            vec!["a", "ab1", "px", "ac1"],
            vec!["b", "bc1", "py", "ab2"],
            vec!["c", "ac2", "pz", "bc2"],
        ]),
    };
    before.points.extend([
        ("ab1", [m, 8.0, 0.0]),
        ("ab2", [8.0, m, 0.0]),
        ("ac1", [m, 0.0, 8.0]),
        ("ac2", [8.0, 0.0, m]),
        ("bc1", [0.0, m, 8.0]),
        ("bc2", [0.0, 8.0, m]),
        ("px", [m, 8.0, 8.0]),
        ("py", [8.0, m, 8.0]),
        ("pz", [8.0, 8.0, m]),
    ]);
    let ball = [8.0, 8.0, 8.0];
    before.edges.extend([
        ("bc1", "bc2", Some(([0.0, 8.0, 8.0], X))),
        ("ac2", "ac1", Some(([8.0, 0.0, 8.0], Y))),
        ("ab1", "ab2", Some(([8.0, 8.0, 0.0], Z))),
        ("py", "pz", Some((ball, X))),
        ("pz", "px", Some((ball, Y))),
        ("px", "py", Some((ball, Z))),
    ]);
    before.faces.extend([
        (
            "round_x",
            (
                cylinder([0.0, 8.0, 8.0], X, Y, 2.0),
                vec![vec!["py", "bc1", "bc2", "pz"]],
            ),
        ),
        (
            "round_y",
            (
                cylinder([8.0, 0.0, 8.0], Y, Z, 2.0),
                vec![vec!["pz", "ac2", "ac1", "px"]],
            ),
        ),
        (
            "round_z",
            (
                cylinder([8.0, 8.0, 0.0], Z, X, 2.0),
                vec![vec!["px", "ab1", "ab2", "py"]],
            ),
        ),
        (
            "ball",
            (
                json!({"kind": "sphere", "center": xyz(ball), "axis": xyz(Z),
                    "ref_direction": xyz(X), "radius": 2.0}),
                vec![vec!["px", "py", "pz"]],
            ),
        ),
    ]);
    [before, after]
}

/// What a Delete Face of `faces` becomes in a design that stores `before` and `after` around
/// it, with `edit` changing the input as the source states it, and whether the history needs
/// the replay comparison.
fn deleted(
    [before, after]: [Value; 2],
    faces: &[&str],
    edit: impl FnOnce(&mut Value),
) -> (Result<Value, String>, bool) {
    let mut source = designed(
        cube(),
        vec![
            design_feature(1, "Shape", native_operation()),
            design_feature(2, "Delete", native_operation()),
        ],
        vec![],
        vec![],
    );
    let mut wire = dutchman_core::ir_wire::to_value(&source.ir).unwrap();
    let scope = wire["design"]["scopes"][0]["definition"].clone();
    wire["design"]["evaluations"] = json!([(1, before), (2, after)].map(|(n, records)| json!({
        "id": format!("test:design:evaluation#{n}"), "scope": scope, "status": "current",
        "of": {"kind": "state", "value": {"kind": "after",
            "value": {"kind": "feature", "value": format!("test:design:feature#{n}")}}},
        "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
            "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
    })));
    *source.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
    let states = dutchman_core::design_history::states::StateIndex::new(&source.ir);
    let mut input = states.input_topology(STEP).unwrap();
    edit(&mut input);
    let faces: Vec<String> = faces.iter().map(|name| id("face", name)).collect();
    let definition = json!({"heal": true, "faces": {"kind": "historical",
        "value": {"state": input["id"], "faces": faces}}});
    let model = json!({"feature_input_topologies": [input]});
    let mut ctx = Context::testing(&model);
    ctx.set_source(&source);
    let row = map(
        &json!({"id": STEP, "name": "Delete"}),
        &definition,
        &mut ctx,
    );
    (row, ctx.topological_replay_required)
}

fn stored(solids: &[Solid; 2]) -> [Value; 2] {
    [solids[0].records(), solids[1].records()]
}

fn assert_points(row: &Value, expected: &[P]) {
    let points = row["faces"].as_array().unwrap();
    assert_eq!(points.len(), expected.len(), "{row}");
    for (point, want) in points.iter().zip(expected) {
        for (got, want) in point.as_array().unwrap().iter().zip(want) {
            assert!((got.as_f64().unwrap() - want).abs() < 1e-9, "{row}");
        }
    }
}

/// `result` stops for `reason`, and the step asks nothing of the replay.
fn assert_refused(result: (Result<Value, String>, bool), reason: &str) {
    let (row, compared) = result;
    let found = row.unwrap_err();
    assert!(found.contains(reason), "{found}");
    assert!(!compared);
}

const OPEN: &str = "don't show its neighbors closing the gap";
const ROUND: &str = "other than a plane or a cylinder";

#[test]
fn a_beveled_edge_is_deleted_by_a_point_halfway_up_it() {
    let (row, compared) = deleted(stored(&post(bevel())), &["band"], |_| {});
    let row = row.unwrap();
    assert_eq!(row["type"], "delete_face");
    assert_eq!(row["heal"], true);
    // The circles start at X, so their middles lie at -X: radius 4.5 at height 7.5.
    assert_points(&row, &[[-4.5, 0.0, 7.5]]);
    assert!(compared);
}

#[test]
fn the_usual_pick_stays_and_needs_no_comparison() {
    // Half the length of the round, at the middle of its quarter turn.
    let out = 8.0 + 2.0 * FRAC_1_SQRT_2;
    let (row, compared) = deleted(stored(&block()), &["round_x"], |_| {});
    assert_points(&row.unwrap(), &[[4.0, out, out]]);
    assert!(!compared);
}

#[test]
fn a_neighbor_on_another_surface_afterward_is_refused() {
    let [before, mut after] = post(bevel());
    after.faces.get_mut("wall").unwrap().0 = cylinder(O, Z, X, 4.9);
    assert_refused(deleted(stored(&[before, after]), &["band"], |_| {}), OPEN);
}

#[test]
fn a_neighbor_without_a_stored_surface_is_refused() {
    let [before, mut after] = stored(&post(bevel()));
    after["surfaces"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["id"] != id("surface", "wall"));
    assert_refused(deleted([before, after], &["band"], |_| {}), OPEN);
}

#[test]
fn a_band_with_an_edge_that_has_no_stored_row_is_refused() {
    let [mut before, after] = post(bevel());
    before.points.push(("hole", [0.0, -4.5, 7.5]));
    before
        .edges
        .push(("hole", "hole", Some(([0.0, -4.2, 7.8], X))));
    before.faces.get_mut("band").unwrap().1.push(vec!["-hole"]);
    let states = stored(&[before, after]);
    // The rows left are the whole boundary of a band without a hole.
    let unread = |input: &mut Value| {
        input["edge_geometry"]
            .as_array_mut()
            .unwrap()
            .retain(|row| row["edge"] != id("edge", "hole:hole"));
    };
    assert_refused(deleted(states.clone(), &["band"], unread), ROUND);
    // Where the curve itself is missing, the state gives no boundary for the face.
    let [mut before, after] = states;
    before["curves"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["id"] != id("curve", "hole:hole"));
    assert_refused(
        deleted([before, after], &["band"], |_| {}),
        "not a unique member",
    );
}

/// The round of radius 1 on the top edge of [`post`].
fn round() -> Value {
    json!({"kind": "torus", "center": xyz([0.0, 0.0, 7.0]), "axis": xyz(Z),
        "ref_direction": xyz(X), "major_radius": 4.0, "minor_radius": 1.0})
}

#[test]
fn the_round_of_a_circular_edge_is_deleted_by_a_point_on_its_tube() {
    let (row, compared) = deleted(stored(&post(round())), &["band"], |_| {});
    // An eighth of a turn up the tube, whose center is at radius 4 and height 7.
    let half = FRAC_1_SQRT_2;
    assert_points(&row.unwrap(), &[[-4.0 - half, 0.0, 7.0 + half]]);
    assert!(compared);
}

#[test]
fn a_round_whose_loops_bound_the_rest_of_the_torus_is_refused() {
    let [mut before, after] = post(round());
    before.faces.get_mut("band").unwrap().1 = vec![vec!["-rim"], vec!["lip"]];
    let result = deleted(stored(&[before, after]), &["band"], |_| {});
    assert_refused(result, "don't show a point inside it");
}

#[test]
fn a_ball_corner_is_deleted_by_a_point_at_its_middle() {
    let (row, compared) = deleted(stored(&block()), &["ball"], |_| {});
    let third = 8.0 + 2.0 / 3.0_f64.sqrt();
    assert_points(&row.unwrap(), &[[third; 3]]);
    assert!(compared);
}

#[test]
fn a_ball_corner_is_refused_without_its_neighbors_or_its_edges() {
    let [before, mut after] = block();
    after.faces.get_mut("x1").unwrap().0 = plane([10.5, 0.0, 0.0], X, Y);
    assert_refused(deleted(stored(&[before, after]), &["ball"], |_| {}), OPEN);
    let unread = |input: &mut Value| {
        input["edge_geometry"]
            .as_array_mut()
            .unwrap()
            .retain(|row| row["edge"] != id("edge", "px:py"));
    };
    assert_refused(deleted(stored(&block()), &["ball"], unread), ROUND);
}

#[test]
fn each_face_of_a_step_gets_its_own_point() {
    let out = 8.0 + 2.0 * FRAC_1_SQRT_2;
    let third = 8.0 + 2.0 / 3.0_f64.sqrt();
    let (row, compared) = deleted(stored(&block()), &["round_z", "ball"], |_| {});
    assert_points(&row.unwrap(), &[[out, out, 4.0], [third; 3]]);
    assert!(compared);
    let all = ["ball", "round_y", "round_x", "round_z"];
    let (row, _) = deleted(stored(&block()), &all, |_| {});
    let expected = [
        [third; 3],
        [out, 4.0, out],
        [4.0, out, out],
        [out, out, 4.0],
    ];
    assert_points(&row.unwrap(), &expected);
}
