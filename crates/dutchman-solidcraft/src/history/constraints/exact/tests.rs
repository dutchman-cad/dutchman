//! Each stand-in takes exactly the freedom its source constraint takes, and still states that
//! constraint where the sketch moves to. Every sketch here is made up for these tests.
use super::super::super::dof::{elsewhere, freedom};
use super::super::super::sketch::Builder;
use super::super::super::Context;
use super::super::map;
use super::*;
use dutchman_core::{Report, Severity};
use std::f64::consts::PI;

const SKETCH: &str = "test:model:sketch#1";

/// How a sketch lies: turned about the origin, mirrored about its x axis first, and scaled.
#[derive(Clone, Copy, Debug)]
struct Place {
    turn: f64,
    mirror: bool,
    scale: f64,
}

const DRAWN: Place = Place {
    turn: 0.0,
    mirror: false,
    scale: 1.0,
};

/// As drawn, turned by 30 degrees, mirrored, both, and drawn in inches.
const PLACES: [Place; 5] = [
    DRAWN,
    Place {
        turn: PI / 6.0,
        ..DRAWN
    },
    Place {
        mirror: true,
        ..DRAWN
    },
    Place {
        turn: PI / 6.0,
        mirror: true,
        scale: 1.0,
    },
    Place {
        scale: 25.4,
        ..DRAWN
    },
];

impl Place {
    fn at(&self, [x, y]: P2) -> Value {
        let y = if self.mirror { -y } else { y };
        let (sin, cos) = self.turn.sin_cos();
        json!({"u": (x * cos - y * sin) * self.scale, "v": (x * sin + y * cos) * self.scale})
    }

    fn line(&self, id: &str, a: P2, b: P2) -> Value {
        entity(
            id,
            json!({"kind": "line", "start": self.at(a), "end": self.at(b)}),
        )
    }

    fn circle(&self, id: &str, center: P2, radius: f64) -> Value {
        entity(
            id,
            json!({"kind": "circle", "center": self.at(center), "radius": radius * self.scale}),
        )
    }

    fn dot(&self, id: &str, at: P2) -> Value {
        entity(id, json!({"kind": "point", "position": self.at(at)}))
    }

    /// Counterclockwise from `from` to `to`, in degrees. Its mirror image runs the other way, so
    /// the image starts where the arc ends.
    fn arc(&self, id: &str, center: P2, radius: f64, from: f64, to: f64) -> Value {
        let (from, to) = if self.mirror {
            (-to, -from)
        } else {
            (from, to)
        };
        entity(
            id,
            json!({"kind": "arc", "center": self.at(center), "radius": radius * self.scale,
                "start_angle": from.to_radians() + self.turn,
                "end_angle": to.to_radians() + self.turn}),
        )
    }
}

fn entity(id: &str, geometry: Value) -> Value {
    json!({"id": id, "sketch": SKETCH, "geometry": geometry, "endpoint_refs": [],
        "construction": false})
}

fn locus(kind: &str, id: &str) -> Value {
    json!({"kind": kind, "value": id})
}

fn on(radius: f64, degrees: f64, [x, y]: P2) -> P2 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [x + radius * cos, y + radius * sin]
}

/// The constraints `definitions` become, with the parameter `d` named `size`.
fn write(
    shapes: &[Value],
    definitions: &[Value],
    parameter: Value,
    target: &str,
) -> (Vec<Value>, Report, Builder) {
    write_turned([1.0, 0.0, 0.0, 1.0], shapes, definitions, parameter, target)
}

/// As [`write`], for `shapes` that `turn` put on other axes than the source sketch has.
fn write_turned(
    turn: [f64; 4],
    shapes: &[Value],
    definitions: &[Value],
    parameter: Value,
    target: &str,
) -> (Vec<Value>, Report, Builder) {
    let rows: Vec<Value> = definitions
        .iter()
        .enumerate()
        .map(|(i, definition)| {
            json!({"id": format!("test:model:sketch-constraint#{i}"), "sketch": SKETCH,
                "definition": definition})
        })
        .collect();
    let model = json!({"sketch_constraints": rows, "parameters": [parameter]});
    let mut ctx = Context::testing(&model);
    ctx.target_version = target.parse().unwrap();
    ctx.params.insert("d".to_owned(), "size".to_owned());
    let mut builder = Builder::default();
    builder.turn = turn;
    let mut report = Report::default();
    for shape in shapes {
        builder.entity(shape, &mut report).unwrap();
    }
    let out = map(SKETCH, "sketch", &ctx, &mut builder, &mut report);
    (out, report, builder)
}

fn length(value: f64) -> Value {
    json!({"id": "d", "value": {"kind": "length", "value": value}})
}

fn angle(degrees: f64) -> Value {
    json!({"id": "d", "value": {"kind": "angle", "value": degrees.to_radians()}})
}

fn types(out: &[Value]) -> Vec<&str> {
    out.iter()
        .map(|row| row["type"].as_str().unwrap())
        .collect()
}

fn detail(report: &Report) -> &str {
    let [loss] = report.losses() else {
        panic!("{:?}", report.losses());
    };
    &loss.detail
}

fn drawn(builder: &Builder) -> (Vec<Value>, Vec<Value>) {
    let points = builder
        .positions
        .iter()
        .enumerate()
        .map(|(index, at)| json!({"pos": at, "fixed": index == 0}))
        .collect();
    let curves = (0..builder.curve_count())
        .map(|index| builder.curve_json(index).unwrap().clone())
        .collect();
    (points, curves)
}

/// The sketch where its constraints let it move to.
struct Moved<'a> {
    builder: &'a Builder,
    at: Vec<P2>,
    radii: Vec<f64>,
}

impl Moved<'_> {
    fn curve(&self, id: &str) -> &Curve {
        let Some(Shape::Curve(curve)) = self.builder.shapes.get(id) else {
            panic!("{id} is no curve");
        };
        curve
    }

    fn point(&self, id: &str) -> P2 {
        let Some(Shape::Point(p)) = self.builder.shapes.get(id) else {
            panic!("{id} is no point");
        };
        self.at[*p]
    }

    fn start(&self, id: &str) -> P2 {
        self.at[self.curve(id).start.unwrap()]
    }

    fn end(&self, id: &str) -> P2 {
        self.at[self.curve(id).end.unwrap()]
    }

    fn center(&self, id: &str) -> P2 {
        self.at[self.curve(id).center.unwrap()]
    }

    fn length(&self, id: &str) -> f64 {
        distance(self.start(id), self.end(id))
    }

    fn radius(&self, id: &str) -> f64 {
        let curve = self.curve(id);
        if curve.kind == "arc" {
            return distance(self.center(id), self.start(id));
        }
        let before = (0..curve.index)
            .filter(|index| self.builder.curve_json(*index).unwrap()["type"] == "circle")
            .count();
        self.radii[before]
    }

    /// How far `b` is from the image of `a` about the point `o`.
    fn off_center(&self, a: P2, b: P2, o: &str) -> f64 {
        let [u, v] = self.point(o);
        distance([2.0 * u - a[0], 2.0 * v - a[1]], b)
    }

    /// How far the line `id` runs from `at`.
    fn away(&self, id: &str, at: P2) -> f64 {
        point_line(at, self.start(id), self.end(id)).unwrap()
    }
}

/// Writes `definition` in every place, and checks that it takes `takes` from the sketch's
/// freedom and that `error` stays zero wherever the sketch can still move to. `parameter` gets
/// the scale of the place.
fn exactly(
    takes: usize,
    shapes: &dyn Fn(&Place) -> Vec<Value>,
    definition: &Value,
    parameter: &dyn Fn(f64) -> Value,
    error: &dyn Fn(&Moved, &Place) -> f64,
) {
    for place in &PLACES {
        let mut plain = Builder::default();
        let mut ignored = Report::default();
        let shapes = shapes(place);
        for shape in &shapes {
            plain.entity(shape, &mut ignored).unwrap();
        }
        let (points, curves) = drawn(&plain);
        let before = freedom(&points, &curves, &[]).unwrap();
        let (out, report, builder) = write(
            &shapes,
            std::slice::from_ref(definition),
            parameter(place.scale),
            "0.69.0",
        );
        assert!(
            report
                .losses()
                .iter()
                .all(|loss| loss.severity == Severity::Info),
            "{place:?}: {:?}",
            report.losses()
        );
        let (points, curves) = drawn(&builder);
        let after = freedom(&points, &curves, &out).unwrap();
        assert_eq!(before - after, takes, "{place:?}: {out:?}");
        for turn in 0..3 {
            let (at, radii) = elsewhere(&points, &curves, &out, turn).unwrap();
            assert!(
                at.iter()
                    .zip(&builder.positions)
                    .any(|(now, was)| distance(*now, *was) > 1e-3 * place.scale),
                "{place:?}: the sketch did not move"
            );
            let moved = Moved {
                builder: &builder,
                at,
                radii,
            };
            let off = error(&moved, place);
            assert!(
                off.abs() <= 1e-4 * place.scale,
                "{place:?}, probe {turn}: off by {off}"
            );
        }
    }
}

fn none(_: f64) -> Value {
    length(1.0)
}

#[test]
fn several_equal_lines_take_one_freedom_each_after_the_first() {
    exactly(
        2,
        &|on| {
            vec![
                on.line("a", [2.0, 1.0], [12.0, 1.0]),
                on.line("b", [3.0, 4.0], [9.0, 12.0]),
                on.line("c", [20.0, 3.0], [20.0, 13.0]),
            ]
        },
        &json!({"kind": "equal_members", "entities": ["a", "b", "c"]}),
        &none,
        &|at, _| (at.length("a") - at.length("b")).abs() + (at.length("a") - at.length("c")).abs(),
    );
}

#[test]
fn held_lengths_and_angles_keep_the_drawn_size() {
    let shapes = |on: &Place| {
        vec![
            on.line("a", [2.0, 1.0], [12.0, 1.0]),
            on.line("b", [3.0, 4.0], [6.0, 8.0]),
        ]
    };
    exactly(
        2,
        &shapes,
        &json!({"kind": "fixed_length", "entities": ["a", "b"]}),
        &none,
        &|at, on| {
            (at.length("a") - 10.0 * on.scale).abs() + (at.length("b") - 5.0 * on.scale).abs()
        },
    );
    exactly(
        1,
        &shapes,
        &json!({"kind": "fixed_angle", "entities": ["b"]}),
        &none,
        &|at, on| {
            let ([ax, ay], [bx, by]) = (at.start("b"), at.end("b"));
            let slope = 4.0_f64.atan2(3.0) * if on.mirror { -1.0 } else { 1.0 } + on.turn;
            // How far the end lies off the drawn direction.
            (bx - ax) * slope.sin() - (by - ay) * slope.cos()
        },
    );
}

#[test]
fn the_middle_of_an_arc_takes_both_freedoms_of_its_point() {
    let middle = on(10.0, 65.0, [3.0, 2.0]);
    exactly(
        2,
        &|on| {
            vec![
                on.arc("a", [3.0, 2.0], 10.0, 20.0, 110.0),
                on.dot("m", middle),
            ]
        },
        &json!({"kind": "midpoint", "point": locus("entity", "m"), "entity": "a"}),
        &none,
        &|at, _| {
            let m = at.point("m");
            (distance(m, at.start("a")) - distance(m, at.end("a"))).abs()
                + (distance(m, at.center("a")) - at.radius("a")).abs()
        },
    );
    let (out, report, _) = write(
        &[
            DRAWN.arc("a", [3.0, 2.0], 10.0, 20.0, 110.0),
            DRAWN.dot("m", on(10.0, 50.0, [3.0, 2.0])),
        ],
        &[json!({"kind": "midpoint", "point": locus("entity", "m"), "entity": "a"})],
        length(1.0),
        "0.69.0",
    );
    assert!(out.is_empty(), "{out:?}");
    assert!(detail(&report).contains("not at the middle of the arc"));
}

#[test]
fn a_line_square_to_a_circle_runs_through_its_center() {
    exactly(
        1,
        &|on| {
            vec![
                on.line("l", [1.0, 2.0], [9.0, 8.0]),
                on.circle("c", [5.0, 5.0], 3.0),
            ]
        },
        &json!({"kind": "perpendicular", "first": "c", "second": "l"}),
        &none,
        &|at, _| at.away("l", at.center("c")),
    );
}

#[test]
fn a_mirror_about_a_point_holds_the_whole_image() {
    let about = json!({"kind": "point_symmetric", "first": locus("entity", "a"),
        "second": locus("entity", "b"), "center": locus("entity", "o")});
    exactly(
        4,
        &|on| {
            vec![
                on.line("a", [5.0, 5.0], [9.0, 7.0]),
                on.line("b", [-1.0, -3.0], [-5.0, -5.0]),
                on.dot("o", [2.0, 1.0]),
            ]
        },
        &about,
        &none,
        &|at, _| {
            at.off_center(at.start("a"), at.start("b"), "o")
                + at.off_center(at.end("a"), at.end("b"), "o")
        },
    );
    exactly(
        3,
        &|on| {
            vec![
                on.circle("a", [10.0, 0.0], 3.0),
                on.circle("b", [-6.0, 2.0], 3.0),
                on.dot("o", [2.0, 1.0]),
            ]
        },
        &about,
        &none,
        &|at, _| {
            at.off_center(at.center("a"), at.center("b"), "o")
                + (at.radius("a") - at.radius("b")).abs()
        },
    );
    exactly(
        5,
        &|on| {
            vec![
                on.arc("a", [10.0, 5.0], 4.0, 20.0, 100.0),
                on.arc("b", [-6.0, -3.0], 4.0, 200.0, 280.0),
                on.dot("o", [2.0, 1.0]),
            ]
        },
        &about,
        &none,
        &|at, _| {
            at.off_center(at.center("a"), at.center("b"), "o")
                + at.off_center(at.start("a"), at.start("b"), "o")
                + at.off_center(at.end("a"), at.end("b"), "o")
        },
    );
}

#[test]
fn a_polygon_keeps_its_center_point_and_its_inner_circle() {
    let center = [7.0, 4.0];
    let corner = |n: usize| on(10.0, 60.0 * n as f64 + 10.0, center);
    let names = ["e0", "e1", "e2", "e3", "e4", "e5"];
    let inner = 10.0 * (PI / 6.0).cos();
    let shapes = |on: &Place| {
        let mut shapes: Vec<Value> = names
            .iter()
            .enumerate()
            .map(|(n, id)| on.line(id, corner(n), corner(n + 1)))
            .collect();
        shapes.push(on.circle("c", center, inner));
        shapes.push(on.dot("o", center));
        shapes
    };
    let polygon = |inscribed: bool| {
        json!({"kind": "polygon", "polygon": {"entities": names,
            "center": locus("entity", "o"), "circle": "c", "inscribed": inscribed}})
    };
    exactly(11, &shapes, &polygon(true), &none, &|at, _| {
        let side = at.length("e0");
        let middle = at.point("o");
        names
            .iter()
            .map(|id| (at.length(id) - side).abs() + (at.away(id, middle) - at.radius("c")).abs())
            .sum()
    });
    // The circle is drawn inside, but the source says the corners are on it.
    let (out, report, _) = write(&shapes(&DRAWN), &[polygon(false)], length(1.0), "0.69.0");
    assert!(out.is_empty(), "{out:?}");
    assert!(
        detail(&report).contains("10 mm to its corners"),
        "{}",
        detail(&report)
    );
}

#[test]
fn a_straight_slot_keeps_its_place_length_width_and_turn() {
    let shapes = |on: &Place| {
        vec![
            on.line("t", [4.0, 5.0], [24.0, 5.0]),
            on.line("b", [4.0, -1.0], [24.0, -1.0]),
            on.arc("l", [4.0, 2.0], 3.0, 90.0, 270.0),
            on.arc("r", [24.0, 2.0], 3.0, -90.0, 90.0),
            on.dot("p", [4.0, 2.0]),
            on.dot("q", [24.0, 2.0]),
        ]
    };
    let slot = |kind: &str| {
        json!({"kind": "slot", "slot": {"kind": {"kind": kind},
            "centers": [locus("entity", "p"), locus("entity", "q")],
            "edges": ["t", "b", "l", "r"]}})
    };
    exactly(5, &shapes, &slot("straight"), &none, &|at, _| {
        (at.radius("l") - at.radius("r")).abs()
            + ["t", "b"]
                .iter()
                .flat_map(|line| [("l", *line), ("r", *line)])
                .map(|(arc, line)| (at.away(line, at.center(arc)) - at.radius(arc)).abs())
                .sum::<f64>()
    });
    let (out, report, _) = write(&shapes(&DRAWN), &[slot("arc")], length(1.0), "0.69.0");
    assert!(out.is_empty(), "{out:?}");
    assert!(detail(&report).contains("requires a slot of two parallel lines"));
}

/// The end of a slot from `a` to `b`: half a turn about their middle.
fn slot_end(on: &Place, id: &str, a: P2, b: P2) -> Value {
    let middle = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let from = (a[1] - middle[1]).atan2(a[0] - middle[0]).to_degrees();
    on.arc(id, middle, distance(a, b) / 2.0, from, from + 180.0)
}

/// A slot 4 wide along an arc of radius 10, from 20 to 110 degrees. Its inner side runs
/// `shift` degrees ahead of the outer one at the start.
fn bent_slot(on: &Place, shift: f64) -> Vec<Value> {
    let c = [3.0, 2.0];
    vec![
        on.arc("outer", c, 12.0, 20.0, 110.0),
        slot_end(on, "far", self::on(12.0, 110.0, c), self::on(8.0, 110.0, c)),
        on.arc("inner", c, 8.0, 20.0 + shift, 110.0),
        slot_end(
            on,
            "near",
            self::on(8.0, 20.0 + shift, c),
            self::on(12.0, 20.0, c),
        ),
        on.dot("p", self::on(10.0, 20.0, c)),
        on.dot("q", self::on(10.0, 110.0, c)),
    ]
}

#[test]
fn a_slot_along_an_arc_keeps_its_place_radius_width_and_ends() {
    // Its edges in any order: a side first, or an end first.
    for (kind, edges) in [
        ("arc", ["outer", "far", "inner", "near"]),
        ("center_arc", ["near", "inner", "outer", "far"]),
    ] {
        let slot = json!({"kind": "slot", "slot": {"kind": {"kind": kind},
            "centers": [locus("entity", "p"), locus("entity", "q")], "edges": edges}});
        // The arcs meet at four corners and share the center of the sides: ten freedoms are
        // left. A slot has six: its center (two), its radius, its width, and its two ends.
        exactly(4, &|on| bent_slot(on, 0.0), &slot, &none, &|at, _| {
            let (outer, inner) = (at.radius("outer"), at.radius("inner"));
            ["near", "far"]
                .into_iter()
                .map(|end| {
                    let away = distance(at.center(end), at.center("outer"));
                    (away - (outer + inner) / 2.0).abs()
                        + (at.radius(end) - (outer - inner) / 2.0).abs()
                })
                .sum::<f64>()
        });
    }
}

#[test]
fn a_bent_slot_whose_end_does_not_touch_its_sides_is_left_out() {
    let slot = json!({"kind": "slot", "slot": {"kind": {"kind": "arc"},
        "centers": [locus("entity", "p"), locus("entity", "q")],
        "edges": ["outer", "far", "inner", "near"]}});
    // By a tenth of a degree the end is as long as the slot is wide to 0.0001 mm, and by five it
    // is not.
    for shift in [0.1, 5.0] {
        let (out, report, builder) = write(
            &bent_slot(&DRAWN, shift),
            std::slice::from_ref(&slot),
            length(1.0),
            "0.69.0",
        );
        assert!(out.is_empty(), "{shift}: {out:?}");
        assert_eq!(report.losses()[0].severity, Severity::Degraded);
        assert_eq!(builder.curve_count(), 4, "a helper was left behind");
    }
}

#[test]
fn an_angle_at_a_corner_point_takes_one_freedom() {
    let corner = [2.0, 1.0];
    exactly(
        1,
        &|at| {
            vec![
                at.dot("p", on(9.0, 15.0, corner)),
                at.dot("o", corner),
                at.dot("q", on(6.0, 65.0, corner)),
            ]
        },
        &json!({"kind": "angle_at_points", "parameter": "d",
            "points": [locus("entity", "p"), locus("entity", "o"), locus("entity", "q")]}),
        &|_| angle(50.0),
        &|at, on| {
            let ([px, py], [x, y], [qx, qy]) = (at.point("p"), at.point("o"), at.point("q"));
            let between = signed_angle([px - x, py - y], [qx - x, qy - y]).unwrap();
            (between.abs() - 50.0_f64.to_radians()) * on.scale
        },
    );
}

#[test]
fn the_gap_between_a_line_and_a_circle_takes_one_freedom() {
    let shapes = |on: &Place| {
        vec![
            on.line("l", [1.0, 1.0], [21.0, 1.0]),
            on.circle("c", [9.0, 12.0], 4.0),
        ]
    };
    let gap = json!({"kind": "distance", "entities": ["l", "c"], "parameter": "d"});
    exactly(1, &shapes, &gap, &|scale| length(7.0 * scale), &|at, on| {
        at.away("l", at.center("c")) - at.radius("c") - 7.0 * on.scale
    });
    // To the center, or on an older SolidCraft, the number is not that gap.
    for (stated, target) in [(11.0, "0.69.0"), (7.0, "0.68.0")] {
        let (out, report, builder) = write(
            &shapes(&DRAWN),
            std::slice::from_ref(&gap),
            length(stated),
            target,
        );
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(report.losses().len(), 1);
        assert_eq!(builder.curve_count(), 2, "a helper was left behind");
    }
}

#[test]
fn a_distance_along_a_sketch_line_takes_one_freedom() {
    let shapes = |on: &Place| {
        vec![
            on.line("rail", [1.0, 1.0], [7.0, 9.0]),
            on.dot("p", [12.0, 3.0]),
            on.dot("q", [4.0, 20.0]),
        ]
    };
    let along = json!({"kind": "distance_along", "first": locus("entity", "p"),
        "second": locus("entity", "q"), "line": "rail", "parameter": "d"});
    // (-8, 17) along (0.6, 0.8).
    exactly(
        1,
        &shapes,
        &along,
        &|scale| length(8.8 * scale),
        &|at, on| {
            let ([ax, ay], [bx, by]) = (at.start("rail"), at.end("rail"));
            let ([px, py], [qx, qy]) = (at.point("p"), at.point("q"));
            let along = (qx - px) * (bx - ax) + (qy - py) * (by - ay);
            along.abs() / at.length("rail") - 8.8 * on.scale
        },
    );
    let (out, report, builder) = write(&shapes(&DRAWN), &[along], length(9.0), "0.69.0");
    assert!(out.is_empty(), "{out:?}");
    assert!(detail(&report).contains("9 mm disagrees with the solved sketch dimension 8.8 mm"));
    assert_eq!(builder.curve_count(), 1, "a helper was left behind");
}

#[test]
fn an_arc_sweep_past_a_half_turn_takes_one_freedom() {
    exactly(
        1,
        &|on| vec![on.arc("a", [3.0, 2.0], 10.0, 20.0, 290.0)],
        &json!({"kind": "arc_angle", "entity": "a", "parameter": "d"}),
        &|_| angle(270.0),
        &|at, on| {
            let [x, y] = at.center("a");
            let ([sx, sy], [ex, ey]) = (at.start("a"), at.end("a"));
            let turn = signed_angle([sx - x, sy - y], [ex - x, ey - y]).unwrap();
            // 270 degrees counterclockwise is 90 clockwise.
            (turn + PI / 2.0) * on.scale
        },
    );
    let (out, report, _) = write(
        &[DRAWN.arc("a", [3.0, 2.0], 10.0, 20.0, 290.0)],
        &[json!({"kind": "arc_angle", "entity": "a", "parameter": "d"})],
        angle(90.0),
        "0.69.0",
    );
    assert!(out.is_empty(), "{out:?}");
    assert!(
        detail(&report).contains("90° disagrees with the solved sketch dimension 270°"),
        "{}",
        detail(&report)
    );
}

#[test]
fn a_relation_to_a_sketch_axis_draws_that_axis_once() {
    let shapes = [
        DRAWN.line("l", [2.0, 3.0], [12.0, 3.0]),
        DRAWN.dot("p", [5.0, 8.0]),
    ];
    let (out, _, builder) = write(
        &shapes,
        &[
            json!({"kind": "parallel", "first": "l", "second": "x_axis"}),
            json!({"kind": "axis_distance", "first": locus("entity", "p"),
                "second": locus("entity", "x_axis"), "parameter": "d"}),
        ],
        length(8.0),
        "0.69.0",
    );
    assert_eq!(types(&out), ["parallel", "point_line_distance"]);
    assert_eq!(out[1]["value"], 8.0);
    assert_eq!(out[1]["param"], "size");
    assert_eq!(builder.curve_count(), 2);
    let axis = builder.curve_json(1).unwrap();
    assert_eq!(
        (&axis["fixed"], &axis["infinite"]),
        (&json!(true), &json!(true))
    );
    assert!(!builder.shapes.contains_key("x_axis"));
    // Nothing is drawn for a relation whose other operand is missing.
    let (out, _, builder) = write(
        &shapes,
        &[json!({"kind": "parallel", "first": "gone", "second": "x_axis"})],
        length(8.0),
        "0.69.0",
    );
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(builder.curve_count(), 1);
}

#[test]
fn a_right_angle_follows_the_side_its_source_names() {
    let shapes = [
        DRAWN.line("a", [1.0, 1.0], [11.0, 1.0]),
        DRAWN.line("b", [2.0, 3.0], [2.0, 9.0]),
    ];
    let write = |sector: Value| {
        let definition = json!({"kind": "angle", "first": "a", "second": "b",
            "parameter": "d", "sector": sector});
        let (out, report, _) = write(&shapes, &[definition], angle(90.0), "0.69.0");
        assert!(report.losses().is_empty(), "{:?}", report.losses());
        out[0].clone()
    };
    let plain = write(Value::Null);
    assert_eq!((&plain["a"], plain.get("flip")), (&json!(0), None));
    let named = write(json!({"kind": "directed",
        "value": {"second_reversed": true, "clockwise": true}}));
    assert_eq!((&named["a"], &named["flip"]), (&json!(1), &json!(true)));
}

#[test]
fn a_radius_whose_number_is_the_diameter_is_a_diameter() {
    let circle = [DRAWN.circle("c", [5.0, 5.0], 4.0)];
    for (kind, stated, written) in [
        ("radius", 4.0, "radius"),
        ("radius", 8.0, "diameter"),
        ("diameter", 8.0, "diameter"),
        ("diameter", 4.0, "radius"),
    ] {
        let definition = json!({"kind": kind, "entity": "c", "parameter": "d"});
        let (out, _, _) = write(&circle, &[definition], length(stated), "0.69.0");
        assert_eq!(types(&out), [written], "{kind} {stated}");
        assert_eq!(out[0]["value"], stated);
        assert_eq!(out[0]["param"], "size");
    }
    let definition = json!({"kind": "radius", "entity": "c", "parameter": "d"});
    let (out, report, _) = write(&circle, &[definition], length(5.0), "0.69.0");
    assert!(out.is_empty(), "{out:?}");
    assert!(detail(&report).contains("5 mm disagrees with the solved sketch dimension 4 mm"));
}

#[test]
fn an_ellipse_keeps_both_of_its_radii() {
    let ellipse = [entity(
        "e",
        json!({"kind": "ellipse", "center": {"u": 3.0, "v": 2.0}, "major_angle": 0.4,
            "major_radius": 9.0, "minor_radius": 5.0}),
    )];
    for (kind, stated, written) in [
        ("major_radius", 9.0, "distance"),
        ("minor_radius", 5.0, "radius"),
    ] {
        let definition = json!({"kind": kind, "entity": "e", "parameter": "d"});
        let (out, report, _) = write(&ellipse, &[definition], length(stated), "0.69.0");
        assert_eq!(types(&out), [written], "{:?}", report.losses());
        assert!((out[0]["value"].as_f64().unwrap() - stated).abs() < 1e-9);
        assert_eq!(out[0]["param"], "size");
    }
}

#[test]
fn a_parameter_is_compared_in_its_own_unit() {
    let line = [DRAWN.line("l", [1.0, 1.0], [39.1, 1.0])];
    let definition = json!({"kind": "distance", "entities": ["l"], "parameter": "d"});
    for expression in [
        "38.1 mm", "3.81 cm", "0.0381 m", "1.5 in", "1.5in", "0.125 ft",
    ] {
        let (out, report, _) = write(
            &line,
            std::slice::from_ref(&definition),
            json!({"id": "d", "expression": expression}),
            "0.69.0",
        );
        assert!(
            report.losses().is_empty(),
            "{expression}: {:?}",
            report.losses()
        );
        assert_eq!(out[0]["param"], "size", "{expression}");
    }
    for (parameter, why) in [
        (
            json!({"id": "d", "expression": "2 in"}),
            "50.8 mm disagrees with the solved sketch dimension 38.1 mm",
        ),
        (
            json!({"id": "d", "value": {"kind": "real", "value": 1.5}}),
            "value 1.5 has no unit",
        ),
        (angle(38.1), "holds an angle, not a length"),
    ] {
        let (out, report, _) = write(
            &line,
            std::slice::from_ref(&definition),
            parameter,
            "0.69.0",
        );
        assert!(out.is_empty(), "{out:?}");
        assert!(detail(&report).contains(why), "{}", detail(&report));
    }
}

#[test]
fn an_arc_length_is_left_out_with_both_numbers() {
    let (out, report, _) = write(
        &[DRAWN.arc("a", [3.0, 2.0], 10.0, 0.0, 90.0)],
        &[json!({"kind": "distance", "entities": ["a"], "parameter": "d"})],
        length(15.0),
        "0.69.0",
    );
    assert!(out.is_empty(), "{out:?}");
    let detail = detail(&report);
    assert!(
        detail.contains("the source states 15 mm, and the curve is 15.707963 mm long"),
        "{detail}"
    );
}

#[test]
fn a_dimension_too_many_is_named_and_the_rest_is_counted() {
    let shapes = [
        DRAWN.line("l", [2.0, 3.0], [12.0, 3.0]),
        DRAWN.circle("c", [7.0, 9.0], 2.0),
    ];
    let definitions = [
        json!({"kind": "horizontal", "entity": "l"}),
        json!({"kind": "distance", "entities": ["l"]}),
        json!({"kind": "horizontal_distance", "first": locus("start", "l"),
            "second": locus("end", "l"), "parameter": "d"}),
        json!({"kind": "perpendicular", "first": "l", "second": "c"}),
    ];
    let (out, report, _) = write(&shapes, &definitions[..3], length(10.0), "0.69.0");
    // The one a parameter drives stays, though it comes later.
    assert_eq!(types(&out), ["horizontal", "distance_x"]);
    assert_eq!(
        detail(&report),
        "1 dimension left out, so that the sketch is not over-constrained or moved (the rest of \
         the sketch already holds it [#2 distance]), 2 kept (horizontal, horizontal distance); \
         its geometry is exact"
    );
    let again = write(&shapes, &definitions[..3], length(10.0), "0.69.0");
    assert_eq!((&out, detail(&report)), (&again.0, detail(&again.1)));
    // With one that no constraint holds, the counts are on that line.
    let (_, report, _) = write(&shapes, &definitions[2..], length(10.0), "0.69.0");
    let detail = detail(&report);
    assert!(
        detail.starts_with("1 of 2 constraints not carried (perpendicular: "),
        "{detail}"
    );
    assert!(
        detail.ends_with(", 1 kept (horizontal distance); its geometry is exact"),
        "{detail}"
    );
}

#[test]
fn a_constraint_written_another_way_is_counted_apart() {
    let (_, report, _) = write(
        &[
            DRAWN.line("l", [1.0, 2.0], [9.0, 8.0]),
            DRAWN.circle("c", [5.0, 5.0], 3.0),
        ],
        &[json!({"kind": "perpendicular", "first": "l", "second": "c"})],
        length(1.0),
        "0.69.0",
    );
    assert_eq!(report.losses()[0].severity, Severity::Info);
    assert_eq!(
        detail(&report),
        "some constraints are written another way with the same effect: 1 replaced \
         (perpendicular as point on curve); its geometry is exact"
    );
}

#[test]
fn a_sign_or_rounding_keeps_the_distance_without_its_parameter() {
    // The point is 8 above the line in every place, turned, mirrored, and scaled with it.
    let definition = json!({"kind": "distance_loci", "first": locus("entity", "p"),
        "second": locus("entity", "l"), "parameter": "d"});
    for place in &PLACES {
        let shapes = [
            place.line("l", [1.0, 1.0], [21.0, 1.0]),
            place.dot("p", [5.0, 9.0]),
        ];
        let size = 8.0 * place.scale;
        for (stated, linked, kept) in [
            (size, true, true),
            // The other side of the line: as it is, the parameter would drive -8.
            (-size, false, true),
            (size + 5e-5, false, true),
            (size + 1e-3, false, false),
            (-size - 1e-3, false, false),
        ] {
            let (out, report, _) = write(
                &shapes,
                std::slice::from_ref(&definition),
                length(stated),
                "0.69.0",
            );
            assert_eq!(out.len(), usize::from(kept), "{place:?} {stated}: {out:?}");
            assert_eq!(report.losses().is_empty(), linked, "{place:?} {stated}");
            if let Some(row) = out.first() {
                assert!((row["value"].as_f64().unwrap() - size).abs() < 1e-9);
                assert_eq!(row.get("param").is_some(), linked);
            }
            if !linked {
                let severity = if kept {
                    Severity::Info
                } else {
                    Severity::Degraded
                };
                assert_eq!(report.losses()[0].severity, severity);
                assert!(detail(&report).contains("disagrees with the solved sketch dimension"));
            }
        }
    }
}

#[test]
fn a_negative_parameter_never_drives_a_size_it_does_not_hold() {
    let line = [DRAWN.line("l", [1.0, 1.0], [21.0, 1.0])];
    let across = json!({"kind": "horizontal_distance", "first": locus("start", "l"),
        "second": locus("end", "l"), "parameter": "d"});
    let long = json!({"kind": "distance", "entities": ["l"], "parameter": "d"});
    for (definition, parameter, rows, linked) in [
        // An evaluated negative length gets a parameter of its magnitude afterwards.
        (&across, length(-20.0), 1, true),
        // Its evaluated value is what shows that, so these two would be linked as -20.
        (
            &across,
            json!({"id": "d", "expression": "-20 mm"}),
            1,
            false,
        ),
        (
            &across,
            json!({"id": "d", "value": {"kind": "real", "value": -20.0}}),
            1,
            false,
        ),
        // A line has no negative length.
        (&long, length(-20.0), 0, false),
    ] {
        let (out, report, _) = write(&line, std::slice::from_ref(definition), parameter, "0.69.0");
        assert_eq!(out.len(), rows, "{out:?}");
        assert!(out.iter().all(|row| row["value"] == 20.0), "{out:?}");
        assert_eq!(out.iter().any(|row| row.get("param").is_some()), linked);
        assert_eq!(report.losses().is_empty(), linked);
    }
}

#[test]
fn a_constraint_that_is_left_out_leaves_no_helper() {
    let shapes = [
        DRAWN.line("rail", [1.0, 1.0], [7.0, 9.0]),
        DRAWN.dot("p", [12.0, 3.0]),
        DRAWN.dot("q", [4.0, 20.0]),
    ];
    let along = json!({"kind": "distance_along", "first": locus("entity", "p"),
        "second": locus("entity", "q"), "line": "rail", "parameter": "d"});
    let to_axis = json!({"kind": "axis_distance", "first": locus("entity", "p"),
        "second": locus("entity", "x_axis"), "parameter": "d"});
    let level = json!({"kind": "equal_distance",
        "first": {"first": locus("entity", "p"), "second": locus("entity", "q")},
        "second": {"first": locus("entity", "q"), "second": locus("entity", "p")}});
    // Only the parameter's unit shows that it holds no length, after the helpers are drawn.
    let angle = json!({"id": "d", "expression": "8.8 deg"});
    let (out, report, builder) = write(&shapes, &[along, to_axis, level.clone()], angle, "0.69.0");
    assert_eq!(types(&out), ["equal"], "{out:?}");
    assert!(detail(&report).starts_with("2 of 3 constraints not carried"));
    // What stays gets the ids and places it has without the ones that went.
    let (alone, _, other) = write(&shapes, &[level], length(1.0), "0.69.0");
    assert_eq!(out, alone);
    assert_eq!(drawn(&builder), drawn(&other));
    assert_eq!(builder.positions.len(), other.positions.len());
}

#[test]
fn a_relation_the_sketch_does_not_show_is_left_out() {
    // The line rises by 2, the point is 8 above the x axis, the circle around it has a radius of
    // 3, and the two lines are 5 and 10 long.
    let shapes = [
        DRAWN.line("l", [2.0, 3.0], [12.0, 5.0]),
        DRAWN.dot("p", [5.0, 8.0]),
        DRAWN.circle("c", [5.0, 8.0], 3.0),
        DRAWN.line("m", [20.0, 1.0], [23.0, 5.0]),
        DRAWN.line("n", [30.0, 1.0], [40.0, 1.0]),
        DRAWN.dot("far", [6.0, 8.0]),
    ];
    let pair = |a: &str, b: &str| json!({"first": locus("start", a), "second": locus("end", b)});
    for (definition, why) in [
        (
            json!({"kind": "parallel", "first": "l", "second": "x_axis"}),
            "2 mm off the axis",
        ),
        (
            json!({"kind": "perpendicular", "first": "x_axis", "second": "l"}),
            "10 mm off the axis",
        ),
        (
            json!({"kind": "collinear", "first": "l", "second": "x_axis"}),
            "5 mm off the axis",
        ),
        (
            json!({"kind": "tangent", "first": "c", "second": "x_axis"}),
            "5 mm off the axis",
        ),
        (
            json!({"kind": "point_on_object", "point": locus("entity", "p"), "entity": "y_axis"}),
            "5 mm off the axis",
        ),
        (
            json!({"kind": "equal_members", "entities": ["m", "n"]}),
            "shows 5 mm and 10 mm, which are not equal",
        ),
        (
            json!({"kind": "equal_distance", "first": pair("m", "m"), "second": pair("n", "n")}),
            "shows 5 mm and 10 mm, which are not equal",
        ),
        (
            json!({"kind": "concentric", "first": "c", "second": "far"}),
            "not at the center",
        ),
    ] {
        let (out, report, builder) = write(&shapes, &[definition], length(1.0), "0.69.0");
        assert!(out.is_empty(), "{out:?}");
        assert!(detail(&report).contains(why), "{}", detail(&report));
        assert_eq!(builder.curve_count(), 4, "{why}: a helper was left behind");
        assert!(builder.axes.is_empty());
    }
}

#[test]
fn a_relation_to_a_sketch_axis_holds_where_the_sketch_shows_it() {
    // Mirrored about the x axis, each of these still touches the axis it names.
    for place in [PLACES[0], PLACES[2], PLACES[4]] {
        let shapes = [
            place.line("level", [2.0, 3.0], [12.0, 3.0]),
            place.line("on", [3.0, 0.0], [9.0, 0.0]),
            place.circle("c", [5.0, 8.0], 8.0),
            place.dot("p", [0.0, 6.0]),
        ];
        for (definition, written) in [
            (
                json!({"kind": "parallel", "first": "level", "second": "x_axis"}),
                "parallel",
            ),
            (
                json!({"kind": "perpendicular", "first": "level", "second": "y_axis"}),
                "perpendicular",
            ),
            (
                json!({"kind": "collinear", "first": "x_axis", "second": "on"}),
                "collinear",
            ),
            (
                json!({"kind": "tangent", "first": "c", "second": "x_axis"}),
                "tangent",
            ),
            (
                json!({"kind": "point_on_object", "point": locus("entity", "p"),
                    "entity": "y_axis"}),
                "point_on_curve",
            ),
        ] {
            let (out, report, builder) = write(&shapes, &[definition], length(1.0), "0.69.0");
            assert_eq!(types(&out), [written], "{place:?}: {:?}", report.losses());
            let axis = builder.curve_json(3).unwrap();
            assert_eq!(axis["construction"], true);
            assert_eq!(builder.axes, [3]);
        }
    }
}

#[test]
fn a_distance_along_a_line_starts_from_the_point_off_that_line() {
    // One point is the end of the measured line, the other lies 3 beside it, 6 along it.
    exactly(
        1,
        &|on| {
            vec![
                on.line("rail", [1.0, 1.0], [11.0, 1.0]),
                on.dot("p", [1.0, 1.0]),
                on.dot("q", [7.0, 4.0]),
            ]
        },
        &json!({"kind": "distance_along", "first": locus("entity", "q"),
            "second": locus("entity", "p"), "line": "rail", "parameter": "d"}),
        &|scale| length(6.0 * scale),
        &|at, on| {
            let ([ax, ay], [bx, by]) = (at.start("rail"), at.end("rail"));
            let ([px, py], [qx, qy]) = (at.point("p"), at.point("q"));
            let along = (qx - px) * (bx - ax) + (qy - py) * (by - ay);
            along.abs() / at.length("rail") - 6.0 * on.scale
        },
    );
}

#[test]
fn a_named_side_of_a_right_angle_is_followed_in_every_place() {
    for place in &PLACES {
        let shapes = [
            place.line("a", [1.0, 1.0], [11.0, 1.0]),
            place.line("b", [2.0, 3.0], [2.0, 9.0]),
        ];
        // From `a` to `b` is a quarter turn: counterclockwise as drawn, clockwise mirrored.
        // SolidCraft's angle runs counterclockwise from its first line to its second.
        for (sector, degrees, from) in [
            ("minor", 90.0, usize::from(place.mirror)),
            ("major", 270.0, usize::from(!place.mirror)),
        ] {
            let definition = json!({"kind": "angle", "first": "a", "second": "b",
                "parameter": "d", "sector": {"kind": sector}});
            let (out, report, _) = write(&shapes, &[definition], angle(degrees), "0.69.0");
            assert!(report.losses().is_empty(), "{:?}", report.losses());
            assert_eq!(out[0]["a"], from, "{place:?} {sector}");
            assert!(out[0].get("flip").is_none(), "{place:?} {sector}");
            assert_eq!(out[0]["param"], "size");
        }
        // 270 degrees is not the smaller angle: two other ways to state it fit now, and one
        // opens the lines where the other closes them.
        let definition = json!({"kind": "angle", "first": "a", "second": "b",
            "parameter": "d", "sector": {"kind": "minor"}});
        let (out, report, _) = write(&shapes, &[definition], angle(270.0), "0.69.0");
        assert!(out.is_empty(), "{out:?}");
        assert!(detail(&report).contains("its 270° is not the side"));
    }
}

#[test]
fn a_clockwise_arc_can_state_a_negative_sweep() {
    // From 110 degrees clockwise to 20: a sweep of -90, written as 90 counterclockwise.
    let arc = [entity(
        "a",
        json!({"kind": "arc", "center": {"u": 3.0, "v": 2.0}, "radius": 10.0,
            "start_angle": 110.0_f64.to_radians(), "end_angle": 20.0_f64.to_radians()}),
    )];
    let stated = |degrees: f64| {
        json!({"kind": "arc_angle", "entity": "a", "parameter": null,
            "stated": degrees.to_radians()})
    };
    let (out, report, _) = write(&arc, &[stated(-90.0)], length(1.0), "0.69.0");
    assert!(report.losses().is_empty(), "{:?}", report.losses());
    assert_eq!(types(&out), ["arc_sweep"]);
    assert_eq!(out[0]["value"], 90.0_f64.to_radians());
    let (out, _, _) = write(&arc, &[stated(-270.0)], length(1.0), "0.69.0");
    assert!(out.is_empty(), "{out:?}");
    // A parameter would drive the sweep as -90.
    let bound = json!({"kind": "arc_angle", "entity": "a", "parameter": "d"});
    let (out, report, _) = write(&arc, &[bound], angle(-90.0), "0.69.0");
    assert!(out.is_empty(), "{out:?}");
    assert!(detail(&report).contains("-90° disagrees with the solved sketch dimension 90°"));
}

#[test]
fn a_reference_distance_keeps_its_helper_in_place() {
    // 8.8 along the line, from a construction line that has to stay square to it.
    let model = json!({"parameters": [length(8.8)], "sketch_constraints": [
        {"id": "test:model:sketch-constraint#0", "sketch": SKETCH, "driving": false,
            "definition": {"kind": "distance_along", "first": locus("entity", "p"),
                "second": locus("entity", "q"), "line": "rail", "parameter": "d"}},
        {"id": "test:model:sketch-constraint#1", "sketch": SKETCH, "driving": false,
            "definition": {"kind": "distance", "entities": ["rail", "side"]}}]});
    let mut ctx = Context::testing(&model);
    ctx.params.insert("d".to_owned(), "size".to_owned());
    let mut builder = Builder::default();
    let mut report = Report::default();
    for shape in [
        DRAWN.line("rail", [1.0, 1.0], [7.0, 9.0]),
        DRAWN.line("side", [11.0, 1.0], [17.0, 9.0]),
        DRAWN.dot("p", [12.0, 3.0]),
        DRAWN.dot("q", [4.0, 20.0]),
    ] {
        builder.entity(&shape, &mut report).unwrap();
    }
    let out = map(SKETCH, "sketch", &ctx, &mut builder, &mut report);
    let driven: Vec<bool> = out.iter().map(|row| row["driven"] == true).collect();
    assert_eq!(
        types(&out),
        [
            "point_on_curve",
            "perpendicular",
            "point_line_distance",
            "parallel",
            "point_line_distance"
        ]
    );
    // The parallel of a reference spacing is between two source lines, so it drives nothing.
    assert_eq!(driven, [false, false, true, true, true]);
}

/// A sketch written `quarters` quarter turns counterclockwise around: where its shapes lie, and
/// how its x and y axes run along the written ones.
fn quarter_turns(quarters: usize) -> (Place, [f64; 4]) {
    let place = Place {
        turn: PI / 2.0 * quarters as f64,
        ..DRAWN
    };
    let turn = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, -1.0, 0.0],
        [-1.0, 0.0, 0.0, -1.0],
        [0.0, -1.0, 1.0, 0.0],
    ][quarters];
    (place, turn)
}

#[test]
fn what_a_constraint_says_of_an_axis_turns_with_the_sketch() {
    // A level line 10 long, an upright one, and two points 8 above the x axis.
    let frames = (0..4).map(quarter_turns).chain([
        (
            Place {
                mirror: true,
                ..DRAWN
            },
            [1.0, 0.0, 0.0, -1.0],
        ),
        (
            Place {
                turn: PI / 2.0,
                mirror: true,
                scale: 1.0,
            },
            [0.0, 1.0, 1.0, 0.0],
        ),
    ]);
    for (frame, (place, turn)) in frames.enumerate() {
        let shapes = [
            place.line("level", [2.0, 3.0], [12.0, 3.0]),
            place.line("upright", [20.0, 1.0], [20.0, 9.0]),
            place.dot("p", [5.0, 8.0]),
            place.dot("q", [9.0, 8.0]),
        ];
        let ends = json!({"first": locus("start", "level"), "second": locus("end", "level")});
        for (definition, size, straight, quarter) in [
            (
                json!({"kind": "horizontal", "entity": "level"}),
                1.0,
                "horizontal",
                "vertical",
            ),
            (
                json!({"kind": "vertical", "entity": "upright"}),
                1.0,
                "vertical",
                "horizontal",
            ),
            (
                json!({"kind": "horizontal_distance", "first": ends["first"],
                    "second": ends["second"], "parameter": "d"}),
                10.0,
                "distance_x",
                "distance_y",
            ),
            (
                json!({"kind": "vertical_distance", "first": {"kind": "origin"},
                    "second": locus("entity", "p"), "parameter": "d"}),
                8.0,
                "distance_y",
                "distance_x",
            ),
            (
                json!({"kind": "same_coordinate", "relation": {"axis": "v",
                    "first": locus("entity", "p"), "second": locus("entity", "q")}}),
                1.0,
                "horizontal_points",
                "vertical_points",
            ),
            (
                json!({"kind": "midpoint_coordinate", "axis": "v", "value": 8.0,
                    "first": locus("entity", "p"), "second": locus("entity", "p")}),
                1.0,
                "distance_y",
                "distance_x",
            ),
            (
                json!({"kind": "axis_distance", "first": locus("entity", "p"),
                    "second": locus("entity", "x_axis"), "parameter": "d"}),
                8.0,
                "point_line_distance",
                "point_line_distance",
            ),
            (
                json!({"kind": "point_coordinate_values", "point": locus("entity", "p"),
                    "values": [5.0, 8.0]}),
                1.0,
                "fix",
                "fix",
            ),
        ] {
            let kind = definition["kind"].clone();
            let (out, report, _) =
                write_turned(turn, &shapes, &[definition], length(size), "0.69.0");
            let written = if turn[0].abs() > 0.5 {
                straight
            } else {
                quarter
            };
            // The middle of two points is written another way, which the report says.
            assert!(
                report
                    .losses()
                    .iter()
                    .all(|loss| loss.severity == Severity::Info),
                "{frame} {kind}: {:?}",
                report.losses()
            );
            assert_eq!(types(&out), [written], "{frame} {kind}");
        }
    }
}

#[test]
fn an_angle_to_an_axis_turns_with_the_sketch() {
    // The line runs 3 up on 4 across: 36.87 degrees from the x axis, and -53.13 from the y axis.
    let slope = 3.0_f64.atan2(4.0).to_degrees();
    for quarters in 0..4 {
        let (place, turn) = quarter_turns(quarters);
        let shapes = [place.line("l", [1.0, 1.0], [5.0, 4.0])];
        for (axis, degrees, own) in [("horizontal", slope, 0), ("vertical", slope - 90.0, 3)] {
            let definition =
                json!({"kind": "angle_to_axis", "entity": "l", "axis": axis, "parameter": "d"});
            let (out, report, builder) =
                write_turned(turn, &shapes, &[definition], angle(degrees), "0.69.0");
            assert!(report.losses().is_empty(), "{:?}", report.losses());
            // SolidCraft's own line angle counts from the written x axis only.
            let written = if quarters == own {
                "line_angle"
            } else {
                "angle"
            };
            assert_eq!(types(&out), [written], "{quarters} {axis}");
            assert_eq!(out[0]["value"], degrees.to_radians());
            assert_eq!(out[0]["param"], "size");
            if quarters == own {
                continue;
            }
            // The fixed line runs along the axis, so the angle needs no other order or half turn.
            assert_eq!((&out[0]["a"], &out[0]["flip"]), (&json!(1), &json!(false)));
            assert_eq!(builder.curve_json(1).unwrap()["fixed"], true);
        }
        // The same angle, from the axis as an operand.
        let definition = json!({"kind": "angle", "first": "x_axis", "second": "l",
            "parameter": "d",
            "sector": {"kind": "directed", "value": {"second_reversed": false, "clockwise": false}}});
        let (out, report, _) = write_turned(turn, &shapes, &[definition], angle(slope), "0.69.0");
        assert!(report.losses().is_empty(), "{:?}", report.losses());
        assert_eq!((&out[0]["a"], out[0].get("flip")), (&json!(1), None));
    }
}

#[test]
fn a_plain_number_that_is_only_rounded_keeps_its_dimension() {
    // Curve ends that share a point can move each end by 0.0001 mm, so 20.00005 can mean 20.
    let shapes = [
        DRAWN.line("l", [1.0, 1.0], [21.0, 1.0]),
        DRAWN.circle("c", [9.0, 12.0], 4.0),
    ];
    let long = |stated: f64| json!({"kind": "distance", "entities": ["l"], "parameter": null, "stated": stated});
    let gap = |stated: f64| json!({"kind": "distance", "entities": ["l", "c"], "parameter": null, "stated": stated});
    let rounded = "; it keeps the size the sketch has";
    for (definition, rows, size, why) in [
        (long(20.0), 1, 20.0, None),
        (long(20.00005), 1, 20.0, Some(rounded)),
        (
            long(20.001),
            0,
            0.0,
            Some("20.001 mm but 20 mm in the sketch"),
        ),
        // The construction circle that touches the line, and the gap of 7 to it.
        (gap(7.0), 2, 7.0, None),
        (gap(6.99995), 2, 7.0, Some(rounded)),
        (gap(6.999), 0, 0.0, Some("6.999 mm disagrees with")),
    ] {
        let (out, report, _) = write(
            &shapes,
            std::slice::from_ref(&definition),
            length(1.0),
            "0.69.0",
        );
        assert_eq!(out.len(), rows, "{definition}: {out:?}");
        // The gap is also counted as written another way.
        let losses: Vec<&str> = report
            .losses()
            .iter()
            .map(|loss| loss.detail.as_str())
            .filter(|detail| !detail.starts_with("some constraints are written another way"))
            .collect();
        match (why, losses.as_slice()) {
            (None, []) => {}
            (Some(why), [detail]) => assert!(detail.contains(why), "{detail}"),
            _ => panic!("{definition}: {losses:?}"),
        }
        if let Some(row) = out.last() {
            assert!(
                (row["value"].as_f64().unwrap() - size).abs() < 1e-9,
                "{row}"
            );
            assert!(row.get("param").is_none(), "{row}");
        }
    }
}

#[test]
fn a_gap_whose_parameter_is_only_rounded_keeps_its_size() {
    let shapes = [
        DRAWN.line("l", [1.0, 1.0], [21.0, 1.0]),
        DRAWN.circle("c", [9.0, 12.0], 4.0),
        DRAWN.dot("p", [9.0, 22.0]),
    ];
    // The line is 7 from the circle, and the point 6.
    for (other, size) in [("l", 7.0), ("p", 6.0)] {
        let definition = json!({"kind": "distance", "entities": [other, "c"], "parameter": "d"});
        for (stated, kept) in [(size + 5e-5, true), (size + 1e-3, false)] {
            let (out, report, _) = write(
                &shapes,
                std::slice::from_ref(&definition),
                length(stated),
                "0.69.0",
            );
            assert_eq!(!out.is_empty(), kept, "{other} {stated}: {out:?}");
            assert!(out.iter().all(|row| row.get("param").is_none()));
            assert!(report.losses().iter().any(|loss| loss
                .detail
                .contains("disagrees with the solved sketch dimension")));
        }
    }
}

#[test]
fn a_relation_that_needs_a_line_without_length_is_left_out() {
    // A point drawn on the sketch origin is a point of its own there.
    let shapes = [DRAWN.dot("o", [0.0, 0.0]), DRAWN.dot("p", [3.0, 4.0])];
    let pair = |id: &str| json!({"first": locus("entity", id), "second": {"kind": "origin"}});
    let (out, report, builder) = write(
        &shapes,
        &[
            json!({"kind": "equal_distance", "first": pair("o"), "second": pair("o")}),
            json!({"kind": "point_symmetric", "first": locus("entity", "o"),
                "second": {"kind": "origin"}, "center": {"kind": "origin"}}),
        ],
        length(1.0),
        "0.69.0",
    );
    assert!(out.is_empty(), "{out:?}");
    assert!(
        detail(&report).contains("has no length"),
        "{}",
        detail(&report)
    );
    assert_eq!(builder.curve_count(), 0, "a helper was left behind");
}

#[test]
fn a_turned_rectangle_keeps_its_width_and_stored_outline() {
    for (place, turn) in (0..4).map(quarter_turns).chain([(
        Place {
            mirror: true,
            ..DRAWN
        },
        [1.0, 0.0, 0.0, -1.0],
    )]) {
        let shapes = [
            place.line("bottom", [0.0, 0.0], [20.0, 0.0]),
            place.line("right", [20.0, 0.0], [20.0, 12.0]),
            place.line("top", [20.0, 12.0], [0.0, 12.0]),
            place.line("left", [0.0, 12.0], [0.0, 0.0]),
        ];
        let definitions = [
            json!({"kind": "horizontal", "entity": "bottom"}),
            json!({"kind": "horizontal", "entity": "top"}),
            json!({"kind": "vertical", "entity": "left"}),
            json!({"kind": "vertical", "entity": "right"}),
            json!({"kind": "horizontal_distance", "first": locus("start", "bottom"),
                "second": locus("end", "bottom"), "parameter": "d"}),
            json!({"kind": "vertical_distance", "first": locus("start", "right"),
                "second": locus("end", "right"), "stated": 12.0}),
        ];
        let (mut out, report, builder) =
            write_turned(turn, &shapes, &definitions, length(20.0), "0.69.0");
        assert!(report.losses().is_empty(), "{:?}", report.losses());
        let width = out.iter().find(|c| c.get("param").is_some()).unwrap();
        assert_eq!(width["value"], 20.0);
        assert_eq!(
            width["type"],
            if turn[0].abs() < 0.5 {
                "distance_y"
            } else {
                "distance_x"
            }
        );
        builder.anchor_at_origin(&mut out);
        let (points, curves) = drawn(&builder);
        assert_eq!(freedom(&points, &curves, &out), Some(0));
        assert!(super::super::super::dof::unshown(&points, &curves, &out).is_empty());
        let (solved, _) = elsewhere(&points, &curves, &out, 0).unwrap();
        for (at, stored) in solved.iter().zip(&builder.positions) {
            assert!(distance(*at, *stored) <= COINCIDENT, "{turn:?}: {solved:?}");
        }
    }
}

#[test]
fn a_revolve_profile_on_its_axis_keeps_its_origin_when_its_height_changes() {
    for height in [15.0, 25.0] {
        for (place, turn) in (0..4).map(quarter_turns).chain([(
            Place {
                mirror: true,
                ..DRAWN
            },
            [1.0, 0.0, 0.0, -1.0],
        )]) {
            let shapes = [
                place.line("bottom", [0.0, 0.0], [10.0, 0.0]),
                place.line("right", [10.0, 0.0], [10.0, height]),
                place.line("top", [10.0, height], [0.0, height]),
                place.line("left", [0.0, height], [0.0, 0.0]),
            ];
            let definitions = [
                json!({"kind": "horizontal", "entity": "bottom"}),
                json!({"kind": "horizontal", "entity": "top"}),
                json!({"kind": "vertical", "entity": "left"}),
                json!({"kind": "vertical", "entity": "right"}),
                json!({"kind": "point_on_object", "point": locus("end", "left"), "entity": "y_axis"}),
                json!({"kind": "horizontal_distance", "first": locus("start", "bottom"),
                    "second": locus("end", "bottom"), "stated": 10.0}),
                json!({"kind": "vertical_distance", "first": locus("start", "right"),
                    "second": locus("end", "right"), "parameter": "d"}),
            ];
            let (mut out, report, builder) =
                write_turned(turn, &shapes, &definitions, length(height), "0.69.0");
            assert!(report.losses().is_empty(), "{:?}", report.losses());
            let before = out.len();
            builder.anchor_at_origin(&mut out);
            assert_eq!(out.len(), before + 1);
            assert_eq!(
                out.last().unwrap()["type"],
                if turn[0].abs() < 0.5 {
                    "vertical_points"
                } else {
                    "horizontal_points"
                }
            );
            let (points, curves) = drawn(&builder);
            assert_eq!(freedom(&points, &curves, &out), Some(0));
            let (solved, _) = elsewhere(&points, &curves, &out, 0).unwrap();
            assert!(distance(solved[1], [0.0, 0.0]) <= COINCIDENT, "{solved:?}");
        }
    }
}

#[test]
fn a_rounded_parameter_and_stated_value_keep_the_measured_dimension() {
    let shapes = [DRAWN.line("bottom", [0.0, 0.0], [20.0, 0.0])];
    let definitions = [json!({"kind": "distance", "entities": ["bottom"],
        "parameter": "d", "stated": 20.00005})];
    let (out, report, _) = write(&shapes, &definitions, length(20.00005), "0.69.0");
    assert_eq!(out.len(), 1, "{:?}", report.losses());
    assert_eq!(out[0]["value"], 20.0);
    assert!(out[0].get("param").is_none());
    assert!(report
        .losses()
        .iter()
        .all(|loss| loss.severity == Severity::Info));
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("without its parameter")));
}

#[test]
fn every_dimension_left_out_is_named_even_after_the_eighth() {
    let shapes = [DRAWN.line("edge", [1.0, 1.0], [21.0, 1.0])];
    let mut definitions = vec![json!({"kind": "distance", "entities": ["edge"], "parameter": "d"})];
    definitions
        .extend((0..12).map(|_| json!({"kind": "distance", "entities": ["edge"], "stated": 20.0})));
    let (out, report, _) = write(&shapes, &definitions, length(20.0), "0.69.0");
    assert_eq!(out.len(), 1);
    let notes = report
        .losses()
        .iter()
        .map(|loss| loss.detail.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for position in 2..=13 {
        assert!(notes.contains(&format!("#{position} ")), "{notes}");
    }
}

#[test]
fn every_dimension_with_unresolved_operands_is_named() {
    let definitions: Vec<Value> = (0..12)
        .map(|_| {
            json!({"kind": "distance",
        "entities": ["missing"], "parameter": "d"})
        })
        .collect();
    let (out, report, _) = write(&[], &definitions, length(20.0), "0.69.0");
    assert!(out.is_empty());
    let note = detail(&report);
    for position in 1..=12 {
        assert!(note.contains(&format!("#{position}")), "{note}");
    }
    assert!(!note.contains("more"), "{note}");
}

#[test]
fn a_relation_missing_the_solved_sketch_is_refused_by_name() {
    let shapes = [DRAWN.line("edge", [1.0, 1.0], [21.0, 3.0])];
    let (out, report, builder) = write(
        &shapes,
        &[json!({"kind": "horizontal", "entity": "edge"})],
        length(20.0),
        "0.69.0",
    );
    assert!(out.is_empty());
    assert!(detail(&report).contains("horizontal: the solved sketch does not show it [#1]"));
    assert_eq!(builder.curve_count(), 1);
}
