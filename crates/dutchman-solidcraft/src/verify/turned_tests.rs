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
    /// Whether the far ends lie in another body, so that they are no faces of this one.
    merged: bool,
    builds: Mutex<usize>,
}

struct Spring {
    /// In degrees.
    twist: f64,
    wires: Vec<P2>,
    stored: bool,
}

fn spring(design: &[u8]) -> Spring {
    let document = crate::saved::document(design).unwrap();
    Spring {
        twist: degrees(document["features"][2]["twist"].as_str().unwrap()).unwrap(),
        wires: list(&document["features"][0]["sketch"], "points")
            .iter()
            .skip(1)
            .map(|point| {
                [
                    point["pos"][0].as_f64().unwrap(),
                    point["pos"][1].as_f64().unwrap(),
                ]
            })
            .collect(),
        stored: document["name"] == "original",
    }
}

impl Spring {
    fn side(&self) -> f64 {
        let path = Straight {
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            length: LENGTH,
            section: self
                .wires
                .iter()
                .map(|center| Curve::Arc(*center, RADIUS, 0.0, TAU))
                .collect(),
        };
        path.side(self.twist.to_radians()) * if self.stored { 1.0 + FIT } else { 1.0 }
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
        json!({"timeline": [], "bodies": [{"name": "Body", "closed": true, "faces": 3,
            "measured_by": "smlib", "volume_mm3": wires * cap * LENGTH,
            "area_mm2": self.side() + 2.0 * wires * cap,
            "center_of_mass": [center[0], center[1], LENGTH / 2.0],
            "bbox": {"min": [-9.0, -9.0, 0.0], "max": [9.0, 9.0, LENGTH]}}]})
    }

    fn faces(&self, merged: bool) -> Value {
        let cap = std::f64::consts::PI * RADIUS * RADIUS;
        let name = |what: &str| {
            if self.stored {
                "F9:face".to_owned()
            } else {
                format!("F2:{what}")
            }
        };
        let mut faces = vec![json!({"name": name("side:c1"), "area": self.side(),
            "point": [RADIUS, 0.0, 1.0], "surface_type": "spline"})];
        for wire in &self.wires {
            for (what, z, facing, angle) in [
                ("start", 0.0, -1.0, 0.0),
                ("end", LENGTH, 1.0, self.twist.to_radians()),
            ] {
                if merged && what == "end" {
                    continue;
                }
                let [x, y] = self.turned(*wire, angle);
                faces.push(
                    json!({"name": name(what), "area": cap, "centroid": [x, y, z],
                    "point": [x, y, z], "plane_normal": [0.0, 0.0, facing],
                    "surface_type": "plane"}),
                );
            }
        }
        json!({"body": "Body", "faces": faces})
    }
}

impl SolidCraftEvaluator for Springs {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        *self.builds.lock().unwrap() += 1;
        Ok(spring(design).measured())
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        _: Duration,
        _: &str,
    ) -> Result<Vec<Value>, String> {
        Ok(commands
            .iter()
            .map(|command| match command["command"].as_str() {
                Some("model.faces") => spring(design).faces(self.merged),
                Some("model.edges") => json!({"body": "Body", "edges": []}),
                _ => spring(design).measured(),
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
        let proven = outcome(&host, &built, 900.0, wires, Twisted::Proven);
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
            let got = outcome(&host, &built, 900.0, wires, Twisted::Proven);
            assert!(matches!(got, Outcome::Differs(_)), "{angle}: {got:?}");
        }
    }
    let mirrored = design("built", -900.0, &ONE);
    let got = outcome(&host, &mirrored, 900.0, &ONE, Twisted::Proven);
    assert!(matches!(got, Outcome::Differs(_)), "{got:?}");
    // The center of mass of two opposite wires says nothing: here the end faces refuse it.
    let built = design("built", 900.1, &TWO);
    let got = outcome(&host, &built, 900.0, &TWO, Twisted::Proven);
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
        let got = outcome(&host, &built, angle, &wires, Twisted::Proven);
        assert!(why(&got).contains("another turn"), "{angle}: {got:?}");
    }
    let merged = Springs {
        merged: true,
        ..Springs::default()
    };
    let built = design("built", 900.0, &ONE);
    let got = outcome(&merged, &built, 900.0, &ONE, Twisted::Proven);
    assert!(why(&got).contains("far end"), "{got:?}");
}

#[test]
fn a_sweep_that_cannot_be_calculated_is_built_with_the_other_turns() {
    let host = Springs::default();
    let mut built = design("built", 900.0, &ONE);
    let got = outcome(&host, &built, 900.0, &ONE, Twisted::Proven);
    assert_eq!((got, *host.builds.lock().unwrap()), (Outcome::Matches, 2));
    // A path whose plane stands on another feature.
    built["features"][1]["plane"] = json!({"type": "feature", "feature": 8});
    let host = Springs::default();
    let got = outcome(&host, &built, 900.0, &ONE, Twisted::Proven);
    assert_eq!(got, Outcome::Matches);
    assert!(*host.builds.lock().unwrap() >= 4);
}

#[test]
fn the_area_of_a_turned_section_is_that_of_the_exact_surface() {
    let along = |section: Curve| Straight {
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        length: 20.0,
        section: vec![section],
    };
    // A line from the path outward sweeps a helicoid.
    let helicoid = along(Curve::Line([0.0, 0.0], [3.0, 0.0]));
    let pace: f64 = 7.0 / 20.0;
    let reach = 3.0 * pace;
    let exact = 20.0 / pace / 2.0 * (reach * reach.hypot(1.0) + reach.asinh());
    assert!((helicoid.side(7.0) - exact).abs() < 1e-3);
    // A circle about the path sweeps a cylinder at any angle.
    let tube = along(Curve::Arc([0.0, 0.0], 3.0, 0.0, TAU));
    assert!((tube.side(7.0) - TAU * 60.0).abs() < 1e-9);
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
