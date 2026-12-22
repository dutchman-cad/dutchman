//! Inventor lofts from a polygon to a full circle.
//!
//! Inventor pairs the two sections by arc length: a fraction of a polygon side goes to the same
//! fraction of the circle's angle. SolidCraft pairs a true circle by its rational quadratic
//! parameter, which lofts a slightly different surface. A periodic fit-point spline through
//! points equally spaced on the circle has a parameter close to arc length, so SolidCraft
//! builds Inventor's shape from it. The spline does not follow the circle's diameter dimension,
//! so the writer uses it only when the replay with the circle differs from the original.

use std::collections::BTreeMap;

use dutchman_core::{Model, Report, Severity};
use serde_json::{json, Value};

use super::History;

/// How many fit points the spline has, equally spaced on the circle.
const POINTS: u32 = 32;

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
}

enum Section {
    Polygon,
    Circle([f64; 2], f64),
}

/// The lofts of `history` whose pairing is known to differ: a two-section solid loft without
/// rails between a polygon and a full circle, from an Inventor source. Lofts with end
/// conditions, tapers or point maps are never mapped, so none of those reaches a history.
pub(crate) fn circle_lofts(history: &History, model: &Model) -> Vec<CircleLoft> {
    let inventor = model
        .ir
        .source
        .as_ref()
        .is_some_and(|source| source.format() == "inventor");
    if inventor {
        find(&history.features)
    } else {
        Vec::new()
    }
}

fn find(features: &[Value]) -> Vec<CircleLoft> {
    features
        .iter()
        .filter_map(|loft| circle_loft(loft, features))
        .collect()
}

fn feature(features: &[Value], id: u64) -> Option<&Value> {
    features
        .iter()
        .find(|feature| feature.get("id").and_then(Value::as_u64) == Some(id))
}

fn circle_loft(loft: &Value, features: &[Value]) -> Option<CircleLoft> {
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
    let mut polygon = false;
    let mut circle = None;
    for (index, row) in sections.iter().enumerate() {
        if row.get("point").is_some() {
            return None;
        }
        let id = row.get("sketch")?.as_u64()?;
        match section(feature(features, id)?)? {
            Section::Polygon => polygon = true,
            Section::Circle(center, radius) => circle = Some((index, id, center, radius)),
        }
    }
    let (section, sketch, center, radius) = circle?;
    Some(CircleLoft {
        loft: loft.get("id")?.as_u64()?,
        section,
        sketch,
        center,
        radius,
    })
    .filter(|_| polygon)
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
    polygon(&curves).then_some(Section::Polygon)
}

/// Whether `curves` are at least three lines that make one closed loop.
fn polygon(curves: &[&Value]) -> bool {
    let ends: Option<Vec<(u64, u64)>> = curves
        .iter()
        .map(|curve| {
            if curve.get("type").and_then(Value::as_str) != Some("line") {
                return None;
            }
            Some((curve.get("a")?.as_u64()?, curve.get("b")?.as_u64()?))
        })
        .collect();
    let Some(mut unused) = ends.filter(|ends| ends.len() >= 3) else {
        return false;
    };
    let (start, mut at) = unused.remove(0);
    while at != start {
        let mut next = unused
            .iter()
            .enumerate()
            .filter(|(_, (a, b))| *a == at || *b == at);
        let Some((index, &(a, b))) = next.next() else {
            return false;
        };
        if next.next().is_some() {
            return false;
        }
        at = if a == at { b } else { a };
        unused.remove(index);
    }
    unused.is_empty()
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
        if let Some(source) = out.sources.get(&loft.loft).copied() {
            out.sources.insert(id, source);
        }
        out.hidden.push(id);
        report.push(
            Severity::Degraded,
            crate::HISTORY,
            format!(
                "{loft_name}: the loft built from the circle differed from the original, so its \
                 round section is a spline through {POINTS} points, in the sketch \"{name}\". \
                 The sketch \"{circle_name}\" is kept, but the loft no longer follows the \
                 circle's diameter dimension"
            ),
        );
    }
    Some((out, report))
}

fn spline_sketch(id: u64, name: &str, plane: Value, circle: &CircleLoft) -> Value {
    let mut points = vec![json!({"id": "origin", "pos": [0.0, 0.0], "fixed": true})];
    points.extend((0..POINTS).map(|k| {
        let angle = std::f64::consts::TAU * f64::from(k) / f64::from(POINTS);
        let [x, y] = circle.center;
        json!({
            "id": format!("p{}", k + 1),
            "pos": [x + circle.radius * angle.cos(), y + circle.radius * angle.sin()],
            "fixed": false,
        })
    }));
    // A periodic spline names its first point again to close.
    let through: Vec<u32> = (1..=POINTS).chain([1]).collect();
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
                     Inventor, so this loft can be slightly smaller"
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
            "points": [{"id": "origin", "pos": [0.0, 0.0]}, {"id": "p1", "pos": [5.0, 3.0]}],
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

    #[test]
    fn only_a_two_section_loft_from_a_polygon_to_a_circle_is_found() {
        let found = find(&[square(1), circle(2), loft()]);
        assert_eq!(
            found,
            [CircleLoft {
                loft: 3,
                section: 1,
                sketch: 2,
                center: [5.0, 3.0],
                radius: 4.0
            }]
        );
        assert!(find(&[square(1), square(2), loft()]).is_empty());
        assert!(find(&[circle(1), circle(2), loft()]).is_empty());
        let open = polygon_sketch(
            1,
            &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            false,
        );
        assert!(find(&[open, circle(2), loft()]).is_empty());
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
            assert!(find(&[square(1), circle(2), other]).is_empty(), "{key}");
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
        assert!(find(&[two, circle(2), loft()]).is_empty());
    }

    #[test]
    fn the_spline_runs_through_equally_spaced_points_of_the_circle_in_its_own_sketch() {
        let mut history = History {
            features: vec![square(1), circle(2), loft()],
            next_id: 4,
            marker: Some(3),
            ..History::default()
        };
        history.sources.insert(3, 7);
        let (out, _) = as_splines(&history, &find(&history.features)).unwrap();
        assert_eq!(out.features.len(), 4);
        assert_eq!(out.features[1], circle(2));
        let sketch = &out.features[2];
        assert_eq!(sketch["id"], 4);
        assert_eq!(sketch["plane"], circle(2)["plane"]);
        assert_eq!(out.features[3]["sections"][0]["sketch"], 1);
        assert_eq!(out.features[3]["sections"][1]["sketch"], 4);
        assert_eq!(out.marker, Some(4));
        assert_eq!(out.next_id, 5);
        assert_eq!(out.sources.get(&4), Some(&7));
        assert_eq!(out.hidden, [4]);
        let spline = &sketch["sketch"]["curves"][0];
        assert_eq!(spline["periodic"], true);
        let through = spline["pts"].as_array().unwrap();
        assert_eq!(through.len(), 33);
        assert_eq!(through.first(), through.last());
        let at = |k: usize| {
            let index = through[k].as_u64().unwrap() as usize;
            let position = &sketch["sketch"]["points"][index]["pos"];
            [
                position[0].as_f64().unwrap() - 5.0,
                position[1].as_f64().unwrap() - 3.0,
            ]
        };
        // Neighbors on a circle of radius 4 are one thirty-second of a turn apart.
        let chord = 2.0 * 4.0 * (std::f64::consts::PI / 32.0).sin();
        for k in 0..32 {
            let (a, b) = (at(k), at(k + 1));
            assert!((a[0].hypot(a[1]) - 4.0).abs() < 1e-12, "{a:?}");
            assert!(((b[0] - a[0]).hypot(b[1] - a[1]) - chord).abs() < 1e-12);
        }
    }
}
