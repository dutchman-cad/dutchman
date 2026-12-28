//! Synthetic exact face data and an independent analytic point classifier. No CAD files or
//! kernel are needed: all sites, measures, and inside/outside answers are calculated here.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use std::f64::consts::PI;
use std::sync::Mutex;

const LIMIT: Duration = Duration::from_secs(60);
const HALF: f64 = 48.0;
const HEIGHT: f64 = 16.0;
const RADIUS: f64 = 2.0;
const DEPTH: f64 = 1.0;

#[derive(Clone, Debug)]
struct Solid {
    sites: Vec<(f64, f64, bool)>,
    round: bool,
    split: bool,
    sheet: bool,
}

impl Solid {
    fn checkerboard(round: bool) -> Self {
        Self {
            sites: vec![
                (-24.0, -24.0, true),
                (24.0, -24.0, false),
                (-24.0, 24.0, false),
                (24.0, 24.0, true),
            ],
            round,
            split: false,
            sheet: false,
        }
    }

    fn swapped(&self) -> Self {
        Self {
            sites: self
                .sites
                .iter()
                .map(|&(x, y, boss)| (x, y, !boss))
                .collect(),
            ..self.clone()
        }
    }

    fn footprint(&self) -> f64 {
        if self.round {
            PI * RADIUS * RADIUS
        } else {
            4.0 * RADIUS * RADIUS
        }
    }

    fn perimeter(&self) -> f64 {
        if self.round {
            2.0 * PI * RADIUS
        } else {
            8.0 * RADIUS
        }
    }

    fn measurements(&self, exact: bool) -> Value {
        if self.sheet {
            return json!({"bodies": [{"name": "Sheet", "volume_mm3": null,
                "area_mm2": 4.0 * HALF * HALF, "closed": false,
                "bbox": {"min": [-HALF, -HALF, 0.0], "max": [HALF, HALF, 0.0]}}],
                "timeline": []});
        }
        let base = 4.0 * HALF * HALF * HEIGHT;
        let piece = self.footprint() * DEPTH;
        let mut volume = base;
        let mut moment = [0.0, 0.0, -base * HEIGHT / 2.0];
        for &(x, y, boss) in &self.sites {
            let sign = if boss { 1.0 } else { -1.0 };
            volume += sign * piece;
            moment = add(moment, sign * piece, [x, y, sign * DEPTH / 2.0]);
        }
        let n = self.sites.len();
        let faces = 6 + n * if self.round { 2 } else { 5 };
        let area = 8.0 * HALF * HALF + 8.0 * HALF * HEIGHT + n as f64 * self.perimeter() * DEPTH;
        json!({"bodies": [{"name": "Patterned block", "volume_mm3": volume,
            "area_mm2": area, "center_of_mass": moment.map(|v| v / volume),
            "bbox": {"min": [-HALF, -HALF, -HEIGHT], "max": [HALF, HALF, DEPTH]},
            "closed": !self.sheet, "measured_by": if exact {"smlib"} else {"mesh"},
            "faces": faces, "edges": 12 + n * 12,
            "kernel": {"faces": faces, "edges": 12 + n * 12, "shells": 1},
            "face_types": {"plane": if self.round {6 + n} else {faces},
                "cylinder": if self.round {n} else {0}}}], "timeline": []})
    }

    fn faces(&self) -> Vec<Value> {
        let plane = |area, point: Point, axis: usize| {
            let normal: Point = std::array::from_fn(|i| if i == axis { 1.0 } else { 0.0 });
            json!({"name": "Face", "area": area, "point": point, "centroid": point,
                "plane_normal": normal})
        };
        if self.sheet {
            let area = 4.0 * HALF * HALF;
            return if self.split {
                vec![
                    plane(area / 2.0, [-HALF / 2.0, 0.0, 0.0], 2),
                    plane(area / 2.0, [HALF / 2.0, 0.0, 0.0], 2),
                ]
            } else {
                vec![plane(area, [0.0; 3], 2)]
            };
        }
        let mut faces = vec![
            plane(4.0 * HALF * HALF, [0.0, 0.0, -HEIGHT], 2),
            plane(
                4.0 * HALF * HALF - self.sites.len() as f64 * self.footprint(),
                [0.0; 3],
                2,
            ),
        ];
        for side in [-HALF, HALF] {
            faces.push(plane(2.0 * HALF * HEIGHT, [side, 0.0, -HEIGHT / 2.0], 0));
            faces.push(plane(2.0 * HALF * HEIGHT, [0.0, side, -HEIGHT / 2.0], 1));
        }
        for &(x, y, boss) in &self.sites {
            let top = if boss { DEPTH } else { -DEPTH };
            if self.split {
                // A rectangular cap split into two equal rectangles. Round tests do not split.
                for dx in [-RADIUS / 2.0, RADIUS / 2.0] {
                    faces.push(plane(self.footprint() / 2.0, [x + dx, y, top], 2));
                }
            } else {
                faces.push(plane(self.footprint(), [x, y, top], 2));
            }
            if self.round {
                faces.push(json!({"name": "Wall", "area": self.perimeter() * DEPTH,
                    "point": [x + RADIUS, y, top / 2.0], "centroid": [x, y, top / 2.0],
                    "surface_type": "cylinder", "cylinder": {"origin": [x, y, 0.0],
                        "axis": [0.0, 0.0, 1.0], "radius": RADIUS}}));
            } else {
                for side in [-RADIUS, RADIUS] {
                    faces.push(plane(2.0 * RADIUS * DEPTH, [x + side, y, top / 2.0], 0));
                    faces.push(plane(2.0 * RADIUS * DEPTH, [x, y + side, top / 2.0], 1));
                }
            }
        }
        faces
    }

    fn inside(&self, [x, y, z]: Point) -> bool {
        let within = |cx: f64, cy: f64| {
            if self.round {
                (x - cx).powi(2) + (y - cy).powi(2) < RADIUS * RADIUS
            } else {
                (x - cx).abs() < RADIUS && (y - cy).abs() < RADIUS
            }
        };
        if x.abs() >= HALF || y.abs() >= HALF || z <= -HEIGHT {
            return false;
        }
        if z < 0.0 {
            !self
                .sites
                .iter()
                .any(|&(cx, cy, boss)| !boss && z > -DEPTH && within(cx, cy))
        } else {
            z < DEPTH
                && self
                    .sites
                    .iter()
                    .any(|&(cx, cy, boss)| boss && within(cx, cy))
        }
    }

    fn classify(&self, point: Point) -> Value {
        // Independent of the listed faces: locate a boundary by testing the analytic solid
        // immediately on either side. Listed points are in the interiors of caps and walls.
        for axis in 0..3 {
            let mut before = point;
            let mut after = point;
            before[axis] -= 1e-7;
            after[axis] += 1e-7;
            if self.inside(before) != self.inside(after) {
                let mut normal = [0.0; 3];
                normal[axis] = if self.inside(before) { 1.0 } else { -1.0 };
                return json!({"class": "on", "normal": normal});
            }
        }
        json!({"class": if self.inside(point) {"inside"} else {"outside"}})
    }
}

#[derive(Debug)]
struct Shapes {
    source: Solid,
    written: Solid,
    exact: bool,
    failure: Option<&'static str>,
    /// How far (mm) below each cap its listed point is, as on a curved face.
    sag: f64,
    queries: Mutex<Vec<usize>>,
}

impl Shapes {
    fn new(source: Solid, written: Solid) -> Self {
        Self {
            source,
            written,
            exact: true,
            failure: None,
            sag: 0.0,
            queries: Mutex::default(),
        }
    }

    fn compare(&self) -> (Outcome, Value, sizes::Note) {
        let mut evidence = Value::Null;
        let outcome = compare_measurements(
            self,
            LIMIT,
            b"history",
            b"original",
            Expected {
                solids: 1,
                ..Expected::default()
            },
            None,
            "Test plate",
            "",
            false,
            Some(&mut evidence),
        );
        let note = sizes::note(&json!({"geometry": evidence}));
        (outcome, evidence, note)
    }
}

impl SolidCraftEvaluator for Shapes {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let solid = if design == b"original" {
            &self.source
        } else {
            &self.written
        };
        Ok(solid.measurements(self.exact))
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        _: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        let solid = if design == b"original" {
            &self.source
        } else {
            &self.written
        };
        commands
            .iter()
            .map(|command| {
                let body = &command["params"]["body"];
                match command["command"].as_str().unwrap() {
                    "model.faces" => {
                        let mut faces = solid.faces();
                        if self.failure == Some("centroid") {
                            faces[0].as_object_mut().unwrap().remove("centroid");
                        }
                        for face in &mut faces {
                            let z = face["point"][2].as_f64().unwrap();
                            if z.abs() == DEPTH {
                                face["name"] = json!("Cap");
                                face["point"][2] = json!(z - self.sag);
                            }
                        }
                        Ok(json!({"body": body, "faces": faces}))
                    }
                    "inspect.classify_points" => {
                        let points = command["params"]["points"].as_array().unwrap();
                        assert!(points.len() <= POINTS);
                        self.queries.lock().unwrap().push(points.len());
                        match self.failure {
                            Some("unsupported") => {
                                return Ok(json!({"error": "command not supported yet"}));
                            }
                            Some("no classes") => {
                                return Err("unknown command `inspect.classify_points`".to_owned());
                            }
                            Some("transport") => return Err("query failed".to_owned()),
                            Some("source query") if label == "original-material" => {
                                return Err("query failed".to_owned());
                            }
                            Some("written query") if label == "history-material" => {
                                return Err("query failed".to_owned());
                            }
                            Some("body") => {
                                return Ok(json!({"body": "Another body", "results": []}));
                            }
                            Some("short") => return Ok(json!({"body": body, "results": []})),
                            _ => {}
                        }
                        let mut results: Vec<Value> = points
                            .iter()
                            .map(|p| solid.classify(serde_json::from_value(p.clone()).unwrap()))
                            .collect();
                        if self.failure == Some("normal") {
                            results[0].as_object_mut().unwrap().remove("normal");
                        }
                        if self.failure == Some("row error") {
                            results[0]["error"] = json!("classification failed");
                        }
                        if self.failure == Some("result error") {
                            return Ok(json!({"body": body, "results": results,
                                "error": "classification failed"}));
                        }
                        Ok(json!({"body": body, "results": results}))
                    }
                    "inspect.distance_to_body" => {
                        let points = command["params"]["points"].as_array().unwrap();
                        let [x, y, z]: Point = serde_json::from_value(points[0].clone()).unwrap();
                        let face = match self.failure {
                            Some("nearest") => {
                                return Ok(json!({"error": "could not measure an exact distance"}));
                            }
                            Some("nearest run") => return Err("query failed".to_owned()),
                            Some("older version") => {
                                return Err("unknown command `inspect.distance_to_body`".to_owned());
                            }
                            Some("another face") => "Wall",
                            _ => "Cap",
                        };
                        // Every cap looks up, so its material is below it.
                        Ok(json!({"body": body, "results": [{"distance_mm": -self.sag,
                            "closest": [x, y, z + self.sag], "face": face}]}))
                    }
                    _ => Err("unexpected command".to_owned()),
                }
            })
            .collect()
    }
}

fn surface(evidence: &Value) -> &Value {
    &evidence["bodies"][0]["checks"]["surfaces"]
}

fn fails_with_name(shapes: &Shapes) {
    let (outcome, evidence, _) = shapes.compare();
    assert!(
        matches!(&outcome, Outcome::Differs(why)
            if why.contains("Test plate") && why.contains("Patterned block")),
        "{outcome:?}"
    );
    assert_eq!(surface(&evidence)["status"], "fail", "{evidence}");
    assert!(surface(&evidence)["written"]
        .as_str()
        .unwrap()
        .contains("material"));
}

#[test]
fn one_swapped_pair_below_the_mesh_centroid_allowance_is_found() {
    let mut source = Solid::checkerboard(false);
    source.sites = vec![(-24.0, 0.0, true), (24.0, 0.0, false)];
    let mut shapes = Shapes::new(source.clone(), source.swapped());
    shapes.exact = false;
    // V = 96² * 16, feature V = 4² * 1. Swapping shifts x by 4 * 16 * 24 / V
    // = 0.0104167 mm, below the existing 0.02736 mm mesh position allowance.
    let a = parse(&shapes.source.measurements(false)).unwrap();
    let b = parse(&shapes.written.measurements(false)).unwrap();
    let checks = evidence::measurements(&a, &b);
    for check in ["volume", "surface_area", "bounding_box", "centroid"] {
        assert_eq!(checks["bodies"][0]["checks"][check]["status"], "pass");
    }
    fails_with_name(&shapes);
}

#[test]
fn square_and_round_checkerboards_keep_all_old_measures_but_fail_the_material_check() {
    for round in [false, true] {
        let source = Solid::checkerboard(round);
        let shapes = Shapes::new(source.clone(), source.swapped());
        assert_eq!(
            shapes.source.measurements(true),
            shapes.written.measurements(true)
        );
        let (outcome, evidence, _) = shapes.compare();
        assert!(matches!(outcome, Outcome::Differs(_)));
        for check in [
            "volume",
            "surface_area",
            "bounding_box",
            "centroid",
            "merged_faces",
            "analytic_faces",
            "closed_shell",
        ] {
            assert_eq!(
                evidence["bodies"][0]["checks"][check]["status"], "pass",
                "{check}"
            );
        }
        // Reaching classify_points means the areas on all supporting surfaces matched too.
        assert!(!shapes.queries.lock().unwrap().is_empty());
        fails_with_name(&shapes);
        // Reversing the pair finds extra material at the source's recessed face too.
        fails_with_name(&Shapes::new(shapes.written, shapes.source));
    }
}

#[test]
fn right_designs_need_no_classification_and_differently_split_faces_pass() {
    for round in [false, true] {
        let source = Solid::checkerboard(round);
        let shapes = Shapes::new(source.clone(), source);
        let (outcome, evidence, note) = shapes.compare();
        assert_eq!((outcome, note), (Outcome::Matches, None), "{evidence}");
        assert!(shapes.queries.lock().unwrap().is_empty());
    }
    let source = Solid::checkerboard(false);
    let shapes = Shapes::new(
        source.clone(),
        Solid {
            split: true,
            ..source
        },
    );
    let (outcome, evidence, note) = shapes.compare();
    assert_eq!((outcome, note), (Outcome::Matches, None), "{evidence}");
    assert_eq!(surface(&evidence)["status"], "pass");
    assert!(!shapes.queries.lock().unwrap().is_empty());
}

#[test]
fn a_listed_point_beside_its_face_is_moved_onto_it() {
    let source = Solid::checkerboard(false);
    let split = Solid {
        split: true,
        ..source.clone()
    };
    let mut shapes = Shapes::new(source.clone(), split);
    shapes.sag = 0.008;
    let (outcome, evidence, note) = shapes.compare();
    assert_eq!((outcome, note), (Outcome::Matches, None), "{evidence}");
    assert_eq!(surface(&evidence)["status"], "pass");
    // Without the nearest point, or with one on another face, the faces stay undecided.
    for failure in ["nearest", "nearest run", "another face"] {
        shapes.failure = Some(failure);
        let (outcome, evidence, _) = shapes.compare();
        assert_eq!(outcome, Outcome::Matches, "{failure}: {evidence}");
        assert_eq!(surface(&evidence)["status"], "not_confirmed", "{failure}");
        assert_eq!(surface(&evidence)["faces_without_partner"], 4, "{failure}");
        // Only a SolidCraft without the command is called too old.
        let reason = surface(&evidence)["reason"].as_str().unwrap();
        assert!(!reason.contains("or newer"), "{failure}: {reason}");
    }
    // One that is says nothing against the design: the look is left out, and the note says so.
    for failure in ["older version", "no classes"] {
        shapes.failure = Some(failure);
        let (outcome, evidence, note) = shapes.compare();
        assert_eq!(outcome, Outcome::Matches, "{failure}: {evidence}");
        assert_eq!(surface(&evidence)["status"], "pass", "{failure}");
        assert_eq!(surface(&evidence)["faces_without_partner"], 4, "{failure}");
        assert!(
            matches!(&note, Some(Ok(said)) if said.contains("SolidCraft 0.70 or newer")),
            "{failure}: {note:?}"
        );
    }
    // Flat faces are checked without the command, so an older version still finds the swap.
    let mut shapes = Shapes::new(source.clone(), source.swapped());
    shapes.failure = Some("older version");
    fails_with_name(&shapes);
    // A shape that trades places is found from such points too.
    let mut shapes = Shapes::new(source.clone(), source.swapped());
    shapes.sag = 0.008;
    fails_with_name(&shapes);
}

#[test]
fn a_mirror_symmetric_part_passes_after_reflection_and_face_reordering() {
    let mut source = Solid::checkerboard(false);
    source.sites = vec![(-24.0, 0.0, true), (24.0, 0.0, true)];
    let written = Solid {
        sites: source
            .sites
            .iter()
            .map(|&(x, y, boss)| (-x, y, boss))
            .collect(),
        split: true,
        ..source.clone()
    };
    let (outcome, evidence, note) = Shapes::new(source, written).compare();
    assert_eq!((outcome, note), (Outcome::Matches, None), "{evidence}");
}

#[test]
fn an_open_sheet_is_not_asked_which_side_is_inside() {
    let source = Solid {
        sheet: true,
        ..Solid::checkerboard(false)
    };
    let shapes = Shapes::new(
        source.clone(),
        Solid {
            split: true,
            ..source
        },
    );
    let eval = parse(&shapes.source.measurements(true)).unwrap();
    let mut evidence = json!({"bodies": [{"source_index": 0, "written_index": 0,
        "measured": "exact", "checks": {}}]});
    assert_eq!(
        surfaces::check(
            &shapes,
            Allowance::new(LIMIT),
            (b"history", b"original"),
            &eval,
            &eval,
            &mut evidence
        ),
        None
    );
    assert_eq!(surface(&evidence)["status"], "pass");
    assert!(shapes.queries.lock().unwrap().is_empty());
}

#[test]
fn unavailable_commands_queries_or_centroids_leave_the_design_unconfirmed_without_refusal() {
    for failure in [
        "unsupported",
        "transport",
        "source query",
        "written query",
        "body",
        "short",
        "centroid",
        "normal",
        "row error",
        "result error",
    ] {
        let source = Solid::checkerboard(false);
        let mut shapes = Shapes::new(source.clone(), source.swapped());
        shapes.failure = Some(failure);
        let (outcome, evidence, note) = shapes.compare();
        assert_eq!(outcome, Outcome::Matches, "{failure}: {evidence}");
        assert!(
            matches!(&note, Some(Err(why)) if why.contains("not confirmed")),
            "{failure}: {note:?}"
        );
        assert_ne!(surface(&evidence)["status"], "pass");
        assert!(surface(&evidence)["reason"].is_string());
    }
}

#[test]
fn only_five_opposite_replay_points_with_deep_source_clearance_prove_a_fault() {
    let source: Vec<At> = [vec![At::Outside; SIDE], vec![At::Inside; SIDE]].concat();
    let mut replay = source.clone();
    assert_eq!(told(&source, &replay), Some(None));
    for point in &mut replay[SIDE..2 * SIDE - 1] {
        *point = At::Outside;
    }
    assert_eq!(told(&source, &replay), Some(Some("no material there")));
    for index in 0..2 * SIDE {
        let mut unclear = source.clone();
        unclear[index] = At::On([0.0, 0.0, 1.0]);
        assert_eq!(told(&unclear, &replay), None, "source point {index}");
    }
    for index in SIDE..2 * SIDE - 1 {
        let mut mixed = replay.clone();
        mixed[index] = At::Inside;
        assert_eq!(told(&source, &mixed), None);
        mixed[index] = At::On([0.0, 0.0, 1.0]);
        assert_eq!(told(&source, &mixed), None);
    }
    assert_eq!(
        told(&source, &[At::Inside; 2 * SIDE]),
        Some(Some("material on both sides of it"))
    );
}

#[test]
fn a_face_near_an_edge_or_in_a_thin_wall_is_confirmed_by_the_same_answers() {
    let clear: Vec<At> = [vec![At::Outside; SIDE], vec![At::Inside; SIDE]].concat();
    let on = At::On([0.0, 0.0, 1.0]);
    // Beside an edge some points of the inner side are outside, in both designs.
    let mut edge = clear.clone();
    edge[SIDE + 1] = At::Outside;
    // In a thin wall the deepest point is out again on the far side.
    let mut thin = clear.clone();
    thin[2 * SIDE - 1] = At::Outside;
    for same in [&edge, &thin] {
        assert_eq!(told(same, same), Some(None));
        let mut close = same.clone();
        close[SIDE + 2] = on;
        assert_eq!(told(same, &close), Some(None), "within the allowance");
        assert_eq!(told(same, &clear), None, "one point says otherwise");
        // The opposite there proves nothing, and doesn't confirm it either.
        assert_eq!(told(same, &[At::Outside; 2 * SIDE]), None);
        assert_eq!(told(same, &[At::Inside; 2 * SIDE]), None);
    }
    // The middle of each side has to answer clearly in both designs.
    for middle in [0, SIDE] {
        let mut unclear = clear.clone();
        unclear[middle] = on;
        assert_eq!(told(&clear, &unclear), None);
        assert_eq!(told(&unclear, &clear), None);
    }
}

#[test]
fn face_limit_leaves_unexamined_faces_undecided_and_commands_bound_the_points() {
    let source = Solid::checkerboard(false);
    let shapes = Shapes::new(source.clone(), source);
    let body = Body {
        names: (
            vec!["Patterned block".into()],
            vec!["Patterned block".into()],
        ),
        alone: vec![
            Alone {
                name: "Cap".to_owned(),
                point: [-24.0, -24.0, DEPTH],
                area: 16.0,
            };
            MAX_ASKED + 1
        ],
        allowed: 0.03,
    };
    let answer = check(
        &shapes,
        Allowance::new(LIMIT),
        (b"history", b"original"),
        std::slice::from_ref(&body),
    );
    assert!(matches!(answer.as_slice(), [Places::Open(1, reason)] if reason.contains("210")));
    assert!(shapes.queries.lock().unwrap().iter().all(|&n| n <= POINTS));
    let before = shapes.queries.lock().unwrap().len();
    let answer = check(
        &shapes,
        Allowance::new(Duration::ZERO),
        (b"history", b"original"),
        &[body],
    );
    assert!(matches!(
        answer.as_slice(),
        [Places::Open(_, surfaces::OUT_OF_TIME)]
    ));
    assert_eq!(shapes.queries.lock().unwrap().len(), before);
    let names = vec!["Piece".to_owned(); MAX_COMMANDS + 1];
    let asked = [(names.as_slice(), vec![[0.0; 3]])];
    assert!(
        classes(&shapes, Allowance::new(LIMIT), b"original", &asked, "limit")
            .is_err_and(|why| why.contains("4,096"))
    );
}
