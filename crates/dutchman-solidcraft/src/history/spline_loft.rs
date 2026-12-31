//! Inventor lofts from a regular polygon to a circle centered on it.
//!
//! Inventor pairs the two sections by arc length: each corner goes to the circle point in its own
//! direction from the center, and a fraction of a side goes to the same fraction of the circle's
//! angle up to the next corner. SolidCraft pairs a true circle by its rational quadratic
//! parameter, which lofts a slightly different surface. A periodic fit-point spline through
//! equally spaced points of the circle, one of them at every corner's angle, has a parameter
//! close to arc length, so SolidCraft builds Inventor's shape from it. With a corner between two
//! fit points it does not. The spline does not follow the circle's diameter dimension, so the
//! writer uses it only when the replay with the circle differs from the original.
//!
//! Which circle points the corners of another polygon, or of a polygon off the circle's center,
//! go to is not established, so those lofts keep their circle.

use std::collections::BTreeMap;

use dutchman_core::{Model, Report, Severity};
use serde_json::{json, Value};

use super::History;

/// The fewest fit points the spline has; it takes the next multiple of the corner count.
const POINTS: u32 = 32;

/// The most corners a polygon may have, well within SolidCraft's 500 spline points.
const CORNERS: usize = 100;

/// How far from regular, centered and parallel a pair of sections may be, as a fraction of the
/// polygon's circumradius (or of a unit normal).
const EPS_SYMMETRY: f64 = 1e-6;

/// A loft between a polygon and a full circle, by the ids of its features in a history.
#[derive(Debug, PartialEq)]
pub(crate) struct CircleLoft {
    loft: u64,
    /// Which of the two sections is the circle.
    section: usize,
    /// The sketch feature that holds the circle.
    sketch: u64,
    center: [f64; 2],
    radius: f64,
    /// The angle of one polygon corner about the center, in the circle's sketch.
    start: f64,
    /// How many fit points the spline takes: a multiple of the corner count.
    points: u32,
}

enum Section {
    /// The corners in loop order, in their sketch.
    Polygon(Vec<[f64; 2]>),
    Circle([f64; 2], f64),
}

/// The lofts of `history` whose pairing is known to differ: a two-section solid loft without
/// rails from a regular polygon to a circle centered on it in a parallel plane, from an Inventor
/// source. Lofts with end conditions, tapers or point maps are never mapped, so none of those
/// reaches a history.
pub(crate) fn circle_lofts(history: &History, model: &Model) -> Vec<CircleLoft> {
    let inventor = model
        .ir
        .source
        .as_ref()
        .is_some_and(|source| source.format() == "inventor");
    if inventor {
        find(history)
    } else {
        Vec::new()
    }
}

fn find(history: &History) -> Vec<CircleLoft> {
    history
        .features
        .iter()
        .filter_map(|loft| circle_loft(loft, history))
        .collect()
}

fn feature(features: &[Value], id: u64) -> Option<&Value> {
    features
        .iter()
        .find(|feature| feature.get("id").and_then(Value::as_u64) == Some(id))
}

fn circle_loft(loft: &Value, history: &History) -> Option<CircleLoft> {
    if loft.get("type").and_then(Value::as_str) != Some("loft")
        || loft.get("rails").is_some()
        || loft.get("suppressed").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let sections = loft.get("sections")?.as_array()?;
    if sections.len() != 2 {
        return None;
    }
    let mut polygon = None;
    let mut circle = None;
    for (index, row) in sections.iter().enumerate() {
        if row.get("point").is_some() {
            return None;
        }
        let id = row.get("sketch")?.as_u64()?;
        let frame = history.frames.get(&id)?;
        match section(feature(&history.features, id)?)? {
            Section::Polygon(corners) => polygon = Some((frame, corners)),
            Section::Circle(center, radius) => circle = Some((index, id, frame, center, radius)),
        }
    }
    let (section, sketch, round, center, radius) = circle?;
    let (flat, corners) = polygon?;
    let (start, points) = corner_angle(flat, &corners, round, center)?;
    Some(CircleLoft {
        loft: loft.get("id")?.as_u64()?,
        section,
        sketch,
        center,
        radius,
        start,
        points,
    })
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    ax * bx + ay * by + az * bz
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

/// Where `point` of a sketch with `frame` lies in model space.
fn placed(frame: &[[f64; 3]; 3], point: [f64; 2]) -> [f64; 3] {
    let [[ox, oy, oz], [xx, xy, xz], [yx, yy, yz]] = *frame;
    let [u, v] = point;
    [
        ox + u * xx + v * yx,
        oy + u * xy + v * yy,
        oz + u * xz + v * yz,
    ]
}

/// The angle of the first of `corners` about the circle's `center`, in the circle's sketch, and
/// the spline's point count. `None` unless the corners make a regular polygon in a plane
/// parallel to the circle's, centered on the circle.
fn corner_angle(
    flat: &[[f64; 3]; 3],
    corners: &[[f64; 2]],
    round: &[[f64; 3]; 3],
    center: [f64; 2],
) -> Option<(f64, u32)> {
    let count = u32::try_from(corners.len())
        .ok()
        .filter(|_| (3..=CORNERS).contains(&corners.len()))?;
    let [_, x, y] = *round;
    let [_, flat_x, flat_y] = *flat;
    let tilt = cross(cross(x, y), cross(flat_x, flat_y));
    if dot(tilt, tilt).sqrt() > EPS_SYMMETRY {
        return None;
    }
    let [cx, cy, cz] = placed(round, center);
    // Each corner as the circle's sketch sees it from the center.
    let around: Vec<[f64; 2]> = corners
        .iter()
        .map(|&corner| {
            let [px, py, pz] = placed(flat, corner);
            let offset = [px - cx, py - cy, pz - cz];
            [dot(offset, x), dot(offset, y)]
        })
        .collect();
    let &[u, v] = around.first()?;
    let reach = u.hypot(v);
    let near = EPS_SYMMETRY * reach;
    let side = 2.0 * reach * (std::f64::consts::PI / f64::from(count)).sin();
    // Corners all as far from the center as the first, joined by sides of the regular length,
    // put the center of the circle at the center of a regular polygon.
    let regular = reach > 0.0
        && around
            .iter()
            .zip(around.iter().cycle().skip(1))
            .all(|(&[u, v], &[next_u, next_v])| {
                (u.hypot(v) - reach).abs() <= near
                    && ((next_u - u).hypot(next_v - v) - side).abs() <= near
            });
    let points = POINTS.div_ceil(count).checked_mul(count)?;
    regular.then(|| (v.atan2(u), points))
}

/// What a sketch feature draws, when its whole profile is one circle or one polygon.
/// Construction curves are not part of the profile.
fn section(feature: &Value) -> Option<Section> {
    if feature.get("type").and_then(Value::as_str) != Some("sketch") {
        return None;
    }
    let sketch = feature.get("sketch")?;
    // Sketch text has curves of its own.
    if sketch.get("links").is_some() {
        return None;
    }
    let curves: Vec<&Value> = sketch
        .get("curves")?
        .as_array()?
        .iter()
        .filter(|curve| curve.get("construction").and_then(Value::as_bool) != Some(true))
        .collect();
    if let [curve] = curves.as_slice() {
        if curve.get("type").and_then(Value::as_str) != Some("circle") {
            return None;
        }
        let at = usize::try_from(curve.get("c")?.as_u64()?).ok()?;
        let position = sketch.get("points")?.get(at)?.get("pos")?;
        let center = [position.get(0)?.as_f64()?, position.get(1)?.as_f64()?];
        let radius = curve.get("r")?.as_f64().filter(|radius| *radius > 0.0)?;
        return Some(Section::Circle(center, radius));
    }
    let corners = polygon(&curves)?
        .into_iter()
        .map(|at| {
            let position = sketch
                .get("points")?
                .get(usize::try_from(at).ok()?)?
                .get("pos")?;
            Some([position.get(0)?.as_f64()?, position.get(1)?.as_f64()?])
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Section::Polygon(corners))
}

/// The point indices around `curves`, when they are at least three lines that make one closed
/// loop.
fn polygon(curves: &[&Value]) -> Option<Vec<u64>> {
    let ends: Option<Vec<(u64, u64)>> = curves
        .iter()
        .map(|curve| {
            if curve.get("type").and_then(Value::as_str) != Some("line") {
                return None;
            }
            Some((curve.get("a")?.as_u64()?, curve.get("b")?.as_u64()?))
        })
        .collect();
    let mut unused = ends.filter(|ends| ends.len() >= 3)?;
    let (start, mut at) = unused.remove(0);
    let mut around = vec![start];
    while at != start {
        around.push(at);
        let mut next = unused
            .iter()
            .enumerate()
            .filter(|(_, (a, b))| *a == at || *b == at);
        let (index, &(a, b)) = next.next()?;
        if next.next().is_some() {
            return None;
        }
        at = if a == at { b } else { a };
        unused.remove(index);
    }
    unused.is_empty().then_some(around)
}

/// `history` with the circle section of each of `lofts` written as a spline in a new, hidden
/// sketch on the circle's plane, just before its loft. The circle sketch stays. The second
/// value says so for each loft. `None` when `lofts` is empty or one cannot be rewritten.
pub(crate) fn as_splines(history: &History, lofts: &[CircleLoft]) -> Option<(History, Report)> {
    if lofts.is_empty() {
        return None;
    }
    let mut out = history.clone();
    let mut report = Report::default();
    for loft in lofts {
        let circle = feature(&out.features, loft.sketch)?;
        let plane = circle.get("plane")?.clone();
        let circle_name = circle.get("name")?.as_str()?.to_owned();
        let loft_name = feature(&out.features, loft.loft)?
            .get("name")?
            .as_str()?
            .to_owned();
        let taken = |name: &str| {
            out.features
                .iter()
                .any(|feature| feature.get("name").and_then(Value::as_str) == Some(name))
        };
        let mut name = format!("{circle_name} spline");
        let mut number = 1u64;
        while taken(&name) {
            number = number.checked_add(1)?;
            name = format!("{circle_name} spline {number}");
        }
        let highest = out
            .features
            .iter()
            .filter_map(|feature| feature.get("id").and_then(Value::as_u64))
            .max()?;
        let id = out.next_id.max(highest.checked_add(1)?);
        out.next_id = id.checked_add(1)?;
        let at = out
            .features
            .iter()
            .position(|feature| feature.get("id").and_then(Value::as_u64) == Some(loft.loft))?;
        *out.features
            .get_mut(at)?
            .get_mut("sections")?
            .get_mut(loft.section)? = json!({"sketch": id, "profiles": {"type": "all"}});
        out.features
            .insert(at, spline_sketch(id, &name, plane, loft));
        if let Some(marker) = out.marker.as_mut() {
            if at < *marker {
                *marker = marker.checked_add(1)?;
            }
        }
        if let Some(frame) = out.frames.get(&loft.sketch).copied() {
            out.frames.insert(id, frame);
        }
        if let Some(source) = out.sources.get(&loft.loft).copied() {
            out.sources.insert(id, source);
        }
        out.hidden.push(id);
        let together = if lofts.len() > 1 {
            ". The design's lofts to a circle are changed together, as the check does not say \
             which of them differed"
        } else {
            ""
        };
        report.push(
            Severity::Degraded,
            crate::HISTORY,
            format!(
                "{loft_name}: the history replayed with a circle differed in volume from the \
                 original, so this loft's round section is a spline through {} points, in the \
                 sketch \"{name}\". The sketch \"{circle_name}\" is kept, but the loft no longer \
                 follows the circle's diameter dimension{together}",
                loft.points
            ),
        );
    }
    Some((out, report))
}

fn spline_sketch(id: u64, name: &str, plane: Value, circle: &CircleLoft) -> Value {
    let mut points = vec![json!({"id": "origin", "pos": [0.0, 0.0], "fixed": true})];
    points.extend((0..circle.points).map(|k| {
        let angle = circle.start + std::f64::consts::TAU * f64::from(k) / f64::from(circle.points);
        let [x, y] = circle.center;
        json!({
            "id": format!("p{}", k + 1),
            "pos": [x + circle.radius * angle.cos(), y + circle.radius * angle.sin()],
            "fixed": false,
        })
    }));
    // A periodic spline names its first point again to close.
    let through: Vec<u32> = (1..=circle.points).chain([1]).collect();
    json!({
        "id": id,
        "name": name,
        "type": "sketch",
        "suppressed": false,
        "plane": plane,
        "sketch": {
            "points": points,
            "curves": [{"id": "s1", "type": "spline", "pts": through, "periodic": true,
                "degree": 3, "construction": false}],
            "constraints": [],
        },
    })
}

/// Says, for each loft of `history` that keeps its circle section, that it can differ.
pub(crate) fn note_circles(history: &History, model: &Model, report: &mut Report) {
    let names: BTreeMap<u64, &str> = history
        .features
        .iter()
        .filter_map(|feature| Some((feature.get("id")?.as_u64()?, feature.get("name")?.as_str()?)))
        .collect();
    for loft in circle_lofts(history, model) {
        if let Some(name) = names.get(&loft.loft) {
            report.push(
                Severity::Info,
                crate::HISTORY,
                format!(
                    "{name}: SolidCraft matches points around a circle differently than \
                     Inventor, so this loft's volume can differ slightly"
                ),
            );
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn polygon_sketch(id: u64, corners: &[[f64; 2]], closed: bool) -> Value {
        let mut points = vec![json!({"id": "origin", "pos": [0.0, 0.0]})];
        points.extend(corners.iter().map(|at| json!({"pos": at})));
        let lines = if closed {
            corners.len()
        } else {
            corners.len() - 1
        };
        let curves: Vec<Value> = (0..lines)
            .map(|k| json!({"type": "line", "a": k + 1, "b": (k + 1) % corners.len() + 1}))
            .collect();
        json!({"id": id, "name": format!("S{id}"), "type": "sketch",
            "sketch": {"points": points, "curves": curves, "constraints": []}})
    }

    fn square(id: u64) -> Value {
        polygon_sketch(
            id,
            &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            true,
        )
    }

    fn circle(id: u64) -> Value {
        json!({"id": id, "name": format!("S{id}"), "type": "sketch",
        "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "10"},
        "sketch": {
            "points": [{"id": "origin", "pos": [0.0, 0.0]}, {"id": "p1", "pos": [5.0, 5.0]}],
            "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 4.0, "construction": false}],
            "constraints": [],
        }})
    }

    fn loft() -> Value {
        json!({"id": 3, "name": "Loft", "type": "loft", "sections": [
            {"sketch": 1, "profiles": {"type": "all"}},
            {"sketch": 2, "profiles": {"type": "all"}},
        ]})
    }

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Y: [f64; 3] = [0.0, 1.0, 0.0];

    /// Sketch 1 on XY and sketch 2 parallel to it 10 mm up, lofted.
    fn history(polygon: Value, round: Value, loft: Value) -> History {
        let mut history = History {
            features: vec![polygon, round, loft],
            next_id: 4,
            ..History::default()
        };
        history.frames.insert(1, [[0.0; 3], X, Y]);
        history.frames.insert(2, [[0.0, 0.0, 10.0], X, Y]);
        history
    }

    /// A regular polygon of circumradius 7 about (5, 5), one corner at `degrees`.
    fn regular(count: u32, degrees: f64) -> Value {
        let corners: Vec<[f64; 2]> = (0..count)
            .map(|k| {
                let angle =
                    degrees.to_radians() + std::f64::consts::TAU * f64::from(k) / f64::from(count);
                [5.0 + 7.0 * angle.cos(), 5.0 + 7.0 * angle.sin()]
            })
            .collect();
        polygon_sketch(1, &corners, true)
    }

    #[test]
    fn only_a_two_section_loft_from_a_centered_regular_polygon_to_a_circle_is_found() {
        let found = find(&history(square(1), circle(2), loft()));
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].loft, found[0].section, found[0].sketch),
            (3, 1, 2)
        );
        assert_eq!((found[0].center, found[0].radius), ([5.0, 5.0], 4.0));
        // The square's first corner is down and left of the center.
        assert!((found[0].start + 135.0_f64.to_radians()).abs() < 1e-12);
        assert_eq!(found[0].points, 32);
        let none = |polygon: Value, round: Value, loft: Value| {
            find(&history(polygon, round, loft)).is_empty()
        };
        assert!(none(square(1), square(2), loft()));
        assert!(none(circle(1), circle(2), loft()));
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert!(none(polygon_sketch(1, &corners, false), circle(2), loft()));
        // A 2:1 rectangle, a rhombus and an irregular quadrilateral about the same center.
        for corners in [
            [[0.0, 2.5], [10.0, 2.5], [10.0, 7.5], [0.0, 7.5]],
            [[0.0, 5.0], [5.0, 2.0], [10.0, 5.0], [5.0, 8.0]],
            [[0.0, 0.0], [11.0, 1.0], [9.0, 10.0], [1.0, 8.0]],
        ] {
            assert!(none(polygon_sketch(1, &corners, true), circle(2), loft()));
        }
        let mut off = circle(2);
        off["sketch"]["points"][1]["pos"] = json!([5.5, 5.0]);
        assert!(none(square(1), off, loft()));
        let mut tilted = history(square(1), circle(2), loft());
        tilted
            .frames
            .insert(2, [[0.0, 0.0, 10.0], X, [0.0, 0.8, 0.6]]);
        assert!(find(&tilted).is_empty());
        for (key, value) in [
            ("rails", json!([{"sketch": 9, "curves": ["l1"]}])),
            ("type", json!("surface_loft")),
            (
                "sections",
                json!([{"sketch": 1}, {"sketch": 2}, {"sketch": 1}]),
            ),
            (
                "sections",
                json!([{"sketch": 1, "point": "origin"}, {"sketch": 2}]),
            ),
        ] {
            let mut other = loft();
            other[key] = value;
            assert!(none(square(1), circle(2), other), "{key}");
        }
    }

    #[test]
    fn two_loops_are_not_one_polygon() {
        let mut two = square(1);
        let points = two["sketch"]["points"].as_array_mut().unwrap();
        points.extend([
            json!({"pos": [20.0, 0.0]}),
            json!({"pos": [30.0, 0.0]}),
            json!({"pos": [20.0, 10.0]}),
        ]);
        two["sketch"]["curves"].as_array_mut().unwrap().extend([
            json!({"type": "line", "a": 5, "b": 6}),
            json!({"type": "line", "a": 6, "b": 7}),
            json!({"type": "line", "a": 7, "b": 5}),
        ]);
        assert!(find(&history(two, circle(2), loft())).is_empty());
    }

    /// The spline's fit points, about the circle's center.
    fn fit_points(sketch: &Value) -> Vec<[f64; 2]> {
        sketch["sketch"]["curves"][0]["pts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|index| {
                let index = usize::try_from(index.as_u64().unwrap()).unwrap();
                let position = &sketch["sketch"]["points"][index]["pos"];
                [
                    position[0].as_f64().unwrap() - 5.0,
                    position[1].as_f64().unwrap() - 5.0,
                ]
            })
            .collect()
    }

    #[test]
    fn the_spline_has_a_fit_point_at_every_corner_and_equal_steps_between() {
        // Corner count, the first corner's angle, the circle sketch's turn, and the points.
        for (corners, degrees, turn, count) in [
            (4, 62.0, 0.0, 32_u32),
            (3, 7.0, 0.0, 33),
            (5, 11.0, 30.0, 35),
            (6, 8.0, 90.0, 36),
        ] {
            let mut source = history(regular(corners, degrees), circle(2), loft());
            let (sin, cos) = f64::to_radians(turn).sin_cos();
            // Turning the circle's sketch turns where its own coordinates put the center.
            let at = [5.0 * cos + 5.0 * sin, 5.0 * cos - 5.0 * sin];
            source
                .frames
                .insert(2, [[0.0, 0.0, 10.0], [cos, sin, 0.0], [-sin, cos, 0.0]]);
            source.features[1]["sketch"]["points"][1]["pos"] = json!(at);
            let (out, _) = as_splines(&source, &find(&source)).unwrap();
            let sketch = &out.features[2];
            let through: Vec<[f64; 2]> = fit_points(sketch)
                .into_iter()
                .map(|[x, y]| [x + 5.0 - at[0], y + 5.0 - at[1]])
                .collect();
            assert_eq!(through.len(), count as usize + 1);
            assert_eq!(through.first(), through.last());
            // Neighbors on a circle of radius 4 are one equal share of a turn apart.
            let chord = 2.0 * 4.0 * (std::f64::consts::PI / f64::from(count)).sin();
            for pair in through.windows(2) {
                let ([x, y], [next_x, next_y]) = (pair[0], pair[1]);
                assert!((x.hypot(y) - 4.0).abs() < 1e-12);
                assert!(((next_x - x).hypot(next_y - y) - chord).abs() < 1e-12);
            }
            for k in 0..corners {
                let angle = (degrees - turn).to_radians()
                    + std::f64::consts::TAU * f64::from(k) / f64::from(corners);
                let corner = [4.0 * angle.cos(), 4.0 * angle.sin()];
                assert!(
                    through
                        .iter()
                        .any(|[x, y]| (x - corner[0]).hypot(y - corner[1]) < 1e-9),
                    "{corners} corners, corner {k}"
                );
            }
        }
    }

    #[test]
    fn the_spline_takes_its_own_sketch_and_the_circle_stays() {
        let mut source = history(square(1), circle(2), loft());
        source.marker = Some(3);
        source.sources.insert(3, 7);
        let (out, _) = as_splines(&source, &find(&source)).unwrap();
        assert_eq!(out.features.len(), 4);
        assert_eq!(out.features[1], circle(2));
        let sketch = &out.features[2];
        assert_eq!(sketch["id"], 4);
        assert_eq!(sketch["plane"], circle(2)["plane"]);
        assert_eq!(sketch["sketch"]["curves"][0]["periodic"], true);
        assert_eq!(out.features[3]["sections"][0]["sketch"], 1);
        assert_eq!(out.features[3]["sections"][1]["sketch"], 4);
        assert_eq!(out.marker, Some(4));
        assert_eq!(out.next_id, 5);
        assert_eq!(out.sources.get(&4), Some(&7));
        assert_eq!(out.hidden, [4]);
    }
}
