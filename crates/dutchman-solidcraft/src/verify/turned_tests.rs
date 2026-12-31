//! Made-up springs: round wires that turn about a straight path, as SolidCraft measures them.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use super::*;
use std::sync::Mutex;

const RADIUS: f64 = 1.5;
const LENGTH: f64 = 30.0;
/// How much larger the area of a fitted surface is.
const FIT: f64 = 3e-5;
const AWAY: Duration = Duration::from_secs(60);

/// Measures a design as the spring that its document states. A design named "original" is the
/// one stored with a fitted surface.
#[derive(Debug, Default)]
struct Springs {
    /// Whether the wires start, or end, inside a plate that is one body with them.
    plate: Option<&'static str>,
    /// Whether a later step cut the second wire away.
    cut: bool,
    /// Every question asked, with the time it was given.
    asked: Mutex<Vec<(String, Duration)>>,
}

impl Springs {
    fn builds(&self) -> usize {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .filter(|(label, _)| label == "other-twist")
            .count()
    }
}

struct Spring {
    /// In degrees.
    twist: f64,
    wires: Vec<P2>,
    stored: bool,
    plate: Option<&'static str>,
}

fn spring(host: &Springs, design: &[u8]) -> Spring {
    let document = crate::saved::document(design).unwrap();
    Spring {
        twist: degrees(document["features"][2]["twist"].as_str().unwrap()).unwrap(),
        wires: list(&document["features"][0]["sketch"], "points")
            .iter()
            .skip(1)
            .take(if host.cut { 1 } else { usize::MAX })
            .map(|point| {
                [
                    point["pos"][0].as_f64().unwrap(),
                    point["pos"][1].as_f64().unwrap(),
                ]
            })
            .collect(),
        stored: document["name"] == "original",
        plate: host.plate,
    }
}

impl Spring {
    fn side(&self, wire: P2) -> f64 {
        let path = Straight {
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            length: LENGTH,
            section: Vec::new(),
        };
        let area: f64 = path
            .pieces(&Curve::Arc(wire, RADIUS, 0.0, TAU), self.twist.to_radians())
            .iter()
            .sum();
        area * if self.stored { 1.0 + FIT } else { 1.0 }
    }

    fn turned(&self, [x, y]: P2, angle: f64) -> P2 {
        let (sin, cos) = angle.sin_cos();
        [x * cos - y * sin, x * sin + y * cos]
    }

    fn measured(&self) -> Value {
        let cap = std::f64::consts::PI * RADIUS * RADIUS;
        let wires = self.wires.iter().map(|_| 1.0).sum::<f64>();
        let mut center = [0.0; 2];
        let steps = 20_000;
        for step in 0..steps {
            let at = (f64::from(step) + 0.5) / f64::from(steps);
            for wire in &self.wires {
                let [x, y] = self.turned(*wire, at * self.twist.to_radians());
                center[0] += x / f64::from(steps) / wires;
                center[1] += y / f64::from(steps) / wires;
            }
        }
        let sides: f64 = self.wires.iter().map(|wire| self.side(*wire)).sum();
        // A plate about the path, on the side of it that the wires do not reach.
        let (plate, ends) = if self.plate.is_some() {
            (1000.0, 1.0)
        } else {
            (0.0, 2.0)
        };
        let volume = wires * cap * LENGTH;
        let center = center.map(|at| at * volume / (volume + plate));
        json!({"timeline": [], "bodies": [{"name": "Body", "closed": true, "faces": 3,
            "measured_by": "smlib", "volume_mm3": volume + plate,
            "area_mm2": sides + ends * wires * cap + plate / 2.0,
            "center_of_mass": [center[0], center[1], LENGTH / 2.0],
            "bbox": {"min": [-9.0, -9.0, 0.0], "max": [9.0, 9.0, LENGTH]}}]})
    }

    /// Its faces, and the round edges between them.
    fn shown(&self) -> (Value, Value) {
        let cap = std::f64::consts::PI * RADIUS * RADIUS;
        let name = |what: &str, wire: usize| match self.stored {
            true => format!("F9:{what}:{wire}"),
            false if what == "side" => format!("F2:side:c{}", wire + 1),
            false => format!("F2:{what}"),
        };
        let (mut faces, mut edges) = (Vec::new(), Vec::new());
        for (at, wire) in self.wires.iter().enumerate() {
            faces.push(json!({"name": name("side", at), "area": self.side(*wire),
                "point": [RADIUS, 0.0, 1.0], "surface_type": "spline"}));
            for (what, z, facing, angle) in [
                ("start", 0.0, -1.0, 0.0),
                ("end", LENGTH, 1.0, self.twist.to_radians()),
            ] {
                let [x, y] = self.turned(*wire, angle);
                let merged = self.plate == Some(what);
                let other = if merged {
                    "F7:top".to_owned()
                } else {
                    name(what, at)
                };
                let on = [x + RADIUS, y, z];
                edges.push(json!({"index": edges.len(), "start": on, "end": on,
                    "mid": [x - RADIUS, y, z], "length": TAU * RADIUS,
                    "name": format!("{other}|{}", name("side", at))}));
                if !merged {
                    faces.push(json!({"name": name(what, at), "area": cap,
                        "centroid": [x, y, z], "point": [x, y, z],
                        "plane_normal": [0.0, 0.0, facing], "surface_type": "plane"}));
                }
            }
        }
        (
            json!({"body": "Body", "faces": faces}),
            json!({"body": "Body", "edges": edges}),
        )
    }
}

impl SolidCraftEvaluator for Springs {
    fn evaluate(&self, design: &[u8], timeout: Duration, label: &str) -> Result<Value, String> {
        self.asked.lock().unwrap().push((label.to_owned(), timeout));
        Ok(spring(self, design).measured())
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        timeout: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.asked.lock().unwrap().push((label.to_owned(), timeout));
        std::thread::sleep(Duration::from_millis(2));
        let spring = spring(self, design);
        let (faces, edges) = spring.shown();
        Ok(commands
            .iter()
            .map(|command| match command["command"].as_str() {
                Some("model.faces") => faces.clone(),
                Some("model.edges") => edges.clone(),
                _ => spring.measured(),
            })
            .collect())
    }
}

/// A sweep of round wires at `wires` along a line of the front plane, turned by `twist` degrees.
fn design(name: &str, twist: f64, wires: &[P2]) -> Value {
    let origin = json!({"id": "origin", "pos": [0.0, 0.0], "fixed": true});
    let mut points = vec![origin.clone()];
    let mut curves = Vec::new();
    for (at, wire) in wires.iter().enumerate() {
        points.push(json!({"id": format!("p{}", at + 1), "pos": wire, "fixed": false}));
        curves.push(
            json!({"id": format!("c{}", at + 1), "type": "circle", "c": at + 1, "r": RADIUS}),
        );
    }
    let loops: Vec<Value> = curves.iter().map(|curve| json!([curve["id"]])).collect();
    json!({"name": name, "features": [
        {"id": 1, "type": "sketch", "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": points, "curves": curves}},
        {"id": 3, "type": "sketch", "plane": {"type": "origin", "name": "XZ"},
            "sketch": {"points": [origin, {"id": "p1", "pos": [0.0, -LENGTH]}],
                "curves": [{"id": "l1", "type": "line", "a": 0, "b": 1}]}},
        {"id": 2, "name": "Spring", "type": "sweep", "suppressed": false, "sketch": 1,
            "profiles": {"type": "curves", "loops": loops}, "operation": "new_body",
            "path_sketch": 3, "path": ["l1"], "twist": format!("{twist} deg")}]})
}

/// The outcome for a rebuilt spring turned by `built` against an original turned by `stored`.
fn outcome(host: &Springs, built: &Value, stored: f64, wires: &[P2], twisted: Twisted) -> Outcome {
    let bytes = |document: &Value| serde_json::to_vec(document).unwrap();
    compare_with_progress(
        host,
        AWAY,
        &bytes(built),
        &bytes(&design("original", stored, wires)),
        Expected {
            solids: 1,
            sheets: 0,
            single_body_regions: 0,
            surfaced: 0,
            uncounted: false,
            twisted,
        },
        None,
        "spring",
        "",
    )
}

const PROVEN: Twisted = Twisted::Proven { read: true };
const ONE: [P2; 1] = [[5.0, 0.0]];
const TWO: [P2; 2] = [[5.0, 0.0], [-5.0, 0.0]];

fn why(outcome: &Outcome) -> &str {
    match outcome {
        Outcome::Differs(why) | Outcome::Unverified(why) => why,
        Outcome::Matches => "",
    }
}

#[test]
fn a_spring_turned_by_the_right_angle_passes_with_the_wider_area_alone() {
    let host = Springs::default();
    for wires in [&ONE[..], &TWO] {
        let built = design("built", 900.0, wires);
        let ordinary = outcome(&host, &built, 900.0, wires, Twisted::No);
        assert!(why(&ordinary).contains("area"), "{ordinary:?}");
        let proven = outcome(&host, &built, 900.0, wires, PROVEN);
        assert_eq!(proven, Outcome::Matches);
    }
}

#[test]
fn a_spring_turned_by_another_angle_is_refused() {
    let host = Springs::default();
    // Half a degree, whole turns, the mirror image, and half a turn, which puts the ends of two
    // wires back in place.
    for wires in [&ONE[..], &TWO] {
        for angle in [900.5, 899.5, 1260.0, 540.0, 720.0, 1080.0] {
            let built = design("built", angle, wires);
            let got = outcome(&host, &built, 900.0, wires, PROVEN);
            assert!(matches!(got, Outcome::Differs(_)), "{angle}: {got:?}");
        }
    }
    let mirrored = design("built", -900.0, &ONE);
    let got = outcome(&host, &mirrored, 900.0, &ONE, PROVEN);
    assert!(matches!(got, Outcome::Differs(_)), "{got:?}");
    // The center of mass of two opposite wires says nothing: here the end faces refuse it.
    let built = design("built", 900.1, &TWO);
    let got = outcome(&host, &built, 900.0, &TWO, PROVEN);
    assert!(why(&got).contains("end face"), "{got:?}");
    let measures = outcome(&host, &built, 900.0, &TWO, Twisted::Compared);
    assert_eq!(measures, Outcome::Matches);
}

#[test]
fn an_angle_that_the_area_does_not_show_keeps_the_ordinary_limit() {
    let host = Springs::default();
    // A wire close to the path sweeps nearly the same area at any angle, and half a turn sweeps
    // the same one either way round.
    for (angle, wires) in [(900.0, [[0.1, 0.0]]), (180.0, [[5.0, 0.0]])] {
        let built = design("built", angle, &wires);
        let got = outcome(&host, &built, angle, &wires, PROVEN);
        assert!(why(&got).contains("another turn"), "{angle}: {got:?}");
    }
}

#[test]
fn a_start_inside_a_plate_leaves_the_far_end_to_settle_the_angle() {
    let host = Springs {
        plate: Some("start"),
        ..Springs::default()
    };
    let turned = |angle: f64, twisted: Twisted| {
        let built = design("built", angle, &ONE);
        outcome(&host, &built, 900.0, &ONE, twisted)
    };
    assert!(why(&turned(900.0, Twisted::No)).contains("area"));
    assert_eq!(turned(900.0, PROVEN), Outcome::Matches);
    for angle in [900.5, 899.5, 1260.0, 540.0] {
        let got = turned(angle, PROVEN);
        assert!(matches!(got, Outcome::Differs(_)), "{angle}: {got:?}");
    }
    // Only a sketch of the source says where a merged start is.
    let got = turned(900.0, Twisted::Proven { read: false });
    assert!(why(&got).contains("start"), "{got:?}");
    let free = Springs::default();
    let built = design("built", 900.0, &ONE);
    let unread = Twisted::Proven { read: false };
    assert_eq!(
        outcome(&free, &built, 900.0, &ONE, unread),
        Outcome::Matches
    );
    // The far end inside the plate shows no angle.
    let merged = Springs {
        plate: Some("end"),
        ..Springs::default()
    };
    let got = outcome(&merged, &built, 900.0, &ONE, PROVEN);
    assert!(why(&got).contains("far end"), "{got:?}");
}

#[test]
fn the_far_end_is_where_the_path_leads_away_from_the_section() {
    let path = |from: f64, to: f64| {
        let mut built = design("built", 900.0, &ONE);
        built["features"][1]["sketch"]["points"][0]["pos"] = json!([0.0, -from]);
        built["features"][1]["sketch"]["points"][1]["pos"] = json!([0.0, -to]);
        let sweep = built["features"][2].clone();
        straight(&built, &sweep).map(|path| (path.origin[2], path.axis[2], path.length))
    };
    assert_eq!(path(0.0, LENGTH), Some((0.0, 1.0, LENGTH)));
    // The same path drawn the other way round.
    assert_eq!(path(LENGTH, 0.0), Some((0.0, 1.0, LENGTH)));
    assert_eq!(path(0.0, -LENGTH), Some((0.0, -1.0, LENGTH)));
    // A section partway along its path turns to both sides.
    assert_eq!(path(-5.0, LENGTH), None);
    // A plate at the end that SolidCraft calls the start is still the far one here.
    let host = Springs {
        plate: Some("start"),
        ..Springs::default()
    };
    let mut built = design("built", 900.0, &ONE);
    built["features"][1]["sketch"]["points"][1]["pos"] = json!([0.0, LENGTH]);
    let got = outcome(&host, &built, 900.0, &ONE, PROVEN);
    assert!(why(&got).contains("end of its path"), "{got:?}");
}

#[test]
fn what_is_left_of_a_cut_sweep_has_to_show_another_turn_itself() {
    let wires = [[0.1, 0.0], [5.0, 0.0]];
    let built = design("built", 900.0, &wires);
    let whole = outcome(&Springs::default(), &built, 900.0, &wires, PROVEN);
    assert_eq!(whole, Outcome::Matches);
    // Only the wire close to the path is left.
    let cut = Springs {
        cut: true,
        ..Springs::default()
    };
    let got = outcome(&cut, &built, 900.0, &wires, PROVEN);
    assert!(why(&got).contains("another turn"), "{got:?}");
    // Of one curve, the part that changes least counts.
    let line = Straight {
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        length: LENGTH,
        section: vec![("l1".to_owned(), Curve::Line([0.0, 0.0], [6.0, 0.0]))],
    };
    let all: f64 = line.pieces(&line.section[0].1, 15.0).iter().sum();
    let change = |left: f64| {
        let left = BTreeMap::from([("l1".to_owned(), left)]);
        line.change(&left, 15.0, 15.0 + TAU).unwrap()
    };
    let other: f64 = line.pieces(&line.section[0].1, 15.0 + TAU).iter().sum();
    assert!((change(all) - (other - all)).abs() < 1e-9);
    assert!(change(all / 20.0) < change(all) / 100.0);
    let unknown = BTreeMap::from([("l9".to_owned(), 1.0)]);
    assert_eq!(line.change(&unknown, 15.0, 20.0), None);
}

#[test]
fn a_sweep_that_cannot_be_calculated_is_built_with_the_other_turns() {
    let host = Springs::default();
    let mut built = design("built", 900.0, &ONE);
    let got = outcome(&host, &built, 900.0, &ONE, PROVEN);
    assert_eq!((got, host.builds()), (Outcome::Matches, 0));
    // A path whose plane stands on another feature.
    built["features"][1]["plane"] = json!({"type": "feature", "feature": 8});
    let host = Springs::default();
    let got = outcome(&host, &built, 900.0, &ONE, PROVEN);
    assert_eq!((got, host.builds()), (Outcome::Matches, 2));
    // Each build and each list has the whole time, however long the ones before it took.
    let asked = host.asked.lock().unwrap();
    let whole: Vec<_> = asked
        .iter()
        .filter(|(label, _)| ["twisted-ends", "other-twist"].contains(&label.as_str()))
        .collect();
    assert_eq!(whole.len(), 4);
    assert!(
        whole.iter().all(|(_, timeout)| *timeout == AWAY),
        "{whole:?}"
    );
    // Then a merged start can't be told from a merged far end.
    let plate = Springs {
        plate: Some("start"),
        ..Springs::default()
    };
    let got = outcome(&plate, &built, 900.0, &ONE, PROVEN);
    assert!(why(&got).contains("start"), "{got:?}");
}

#[test]
fn the_area_of_a_turned_section_is_that_of_the_exact_surface() {
    let along = |section: Curve| Straight {
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        length: 20.0,
        section: vec![("c1".to_owned(), section)],
    };
    // A line from the path outward sweeps a helicoid.
    let helicoid = along(Curve::Line([0.0, 0.0], [3.0, 0.0]));
    let pace: f64 = 7.0 / 20.0;
    let reach = 3.0 * pace;
    let exact = 20.0 / pace / 2.0 * (reach * reach.hypot(1.0) + reach.asinh());
    let side = |of: &Straight| -> f64 { of.pieces(&of.section[0].1, 7.0).iter().sum() };
    assert!((side(&helicoid) - exact).abs() < 1e-3);
    // A circle about the path sweeps a cylinder at any angle.
    let tube = along(Curve::Arc([0.0, 0.0], 3.0, 0.0, TAU));
    assert!((side(&tube) - TAU * 60.0).abs() < 1e-9);
}

#[test]
fn an_end_face_repeats_after_the_turn_that_puts_it_back() {
    let square = [
        [2.0, 2.0, 9.0],
        [-2.0, 2.0, 9.0],
        [-2.0, -2.0, 9.0],
        [2.0, -2.0, 9.0],
    ];
    let up = [0.0, 0.0, 1.0];
    let path = |x: f64| Straight {
        origin: [x, 0.0, 0.0],
        axis: up,
        length: 9.0,
        section: Vec::new(),
    };
    let turn = |points: &[P3], x: f64| repeats(points, up, Some(&path(x)), 1e-3).to_degrees();
    assert!((turn(&square, 0.0) - 90.0).abs() < 1e-6);
    assert!((turn(&square, 1.0) - 360.0).abs() < 1e-6);
    let oblong = square.map(|[x, y, z]| [2.0 * x, y, z]);
    assert!((turn(&oblong, 0.0) - 180.0).abs() < 1e-6);
    assert!((turn(&[[5.0, 0.0, 9.0]], 0.0) - 360.0).abs() < 1e-6);
}

#[test]
fn the_other_turns_are_those_nearest_in_area() {
    let near = |angle: f64, turn: f64| -> Vec<i64> {
        others(f64::to_radians(angle), f64::to_radians(turn))
            .into_iter()
            .map(|other| serde_json::from_str(&format!("{:.0}", other.to_degrees())).unwrap())
            .collect()
    };
    // -900 is the mirror image, which is built and compared on its own.
    assert_eq!(near(900.0, 360.0), [1260, 540]);
    assert_eq!(near(370.0, 360.0), [730, 10, -350, -710]);
    assert_eq!(near(-400.0, 360.0), [-760, -40, 320, 680]);
    assert_eq!(near(45.0, 90.0), [135, -45]);
}
