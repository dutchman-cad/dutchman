//! The curves of a whole sketch that is used as a path, in the order their ends give.
//!
//! A path that names a whole sketch lists no curves. When the sketch's ordinary curves join end
//! to end as one chain without a branch, only one order is possible, read from one side or from
//! the other. Which side comes first is not in the file, and we don't say it is.

use std::collections::BTreeMap;

use serde_json::Value;

use super::super::json::{rows, text};
use super::geometry::{self, along, dot, number, P3};
use super::loops::{self, JOIN};
use super::{spatial, Source};

/// The most curves a whole sketch may have as a path.
const MAX_CURVES: usize = 256;
/// Straight steps a curved piece is measured in.
const STEPS: u32 = 64;
/// Halvings of the search for the nearest point of a curved piece.
const NARROWINGS: u32 = 60;

/// Curves that join end to end.
#[derive(Debug, PartialEq)]
pub(super) struct Chain<'a> {
    pub(super) curves: Vec<&'a str>,
    /// Whether several curves end where they began.
    pub(super) closed: bool,
}

/// Which end of a curve is meant: `false` is its start, and `true` its end.
type End = bool;

struct Strand<'a> {
    id: &'a str,
    curve: Value,
    space: bool,
    /// Points along the curve from its start to its end, each with its parameter.
    points: Vec<(f64, P3)>,
}

fn distance(a: P3, b: P3) -> f64 {
    let apart = along(a, b, -1.0);
    dot(apart, apart).sqrt()
}

fn near(a: P3, b: P3) -> bool {
    distance(a, b) <= JOIN
}

/// The point of a sketch curve at parameter `t`. A flat sketch lies at a height of zero.
fn point(curve: &Value, space: bool, t: f64) -> Option<P3> {
    let at = if space {
        geometry::curve_point(curve, t)?
    } else {
        let [x, y] = loops::flat_point(curve, t)?;
        [x, y, 0.0]
    };
    at.iter().all(|n| n.is_finite()).then_some(at)
}

/// Whether the curve is a full circle or ellipse, which has no ends.
fn is_ring(curve: &Value) -> bool {
    match text(curve, "kind") {
        Some("circle") => true,
        Some("ellipse") => curve.get("from").is_none(),
        _ => false,
    }
}

/// The part of its carrier that the curve covers.
fn range(curve: &Value) -> Option<(f64, f64)> {
    let ends = match text(curve, "kind") {
        Some("parabola" | "hyperbola") => number(curve, "from").zip(number(curve, "to")),
        _ => loops::range(curve),
    };
    ends.filter(|(from, to)| from.is_finite() && to.is_finite() && from < to)
}

/// Points along a curve from its start to its end, each with its parameter. `space` says that it is
/// a curve of a 3D sketch.
fn samples(curve: &Value, space: bool) -> Option<Vec<(f64, P3)>> {
    let (from, to) = range(curve)?;
    let steps = if text(curve, "kind") == Some("line") {
        1
    } else {
        STEPS
    };
    (0..=steps)
        .map(|step| {
            let t = from + (to - from) * f64::from(step) / f64::from(steps);
            Some((t, point(curve, space, t)?))
        })
        .collect()
}

/// The two ends of a curve, `None` when they are not known or it has none.
pub(super) fn ends(curve: &Value, space: bool) -> Option<[P3; 2]> {
    if is_ring(curve) {
        return None;
    }
    let (from, to) = range(curve)?;
    Some([point(curve, space, from)?, point(curve, space, to)?])
}

/// Whether two pieces meet at both of their ends. Both ways around such a ring begin with the
/// first piece and go on with the second, so their order doesn't say which way is meant.
pub(super) fn both_ends_meet([a, b]: [P3; 2], [c, d]: [P3; 2]) -> bool {
    (near(a, c) && near(b, d)) || (near(a, d) && near(b, c))
}

/// Whether pieces with these ends are one unbranched chain in the order they are listed in.
/// `None` when they are not, and otherwise whether the last one ends where the first begins.
pub(super) fn listed_in_order(ends: &[[P3; 2]]) -> Option<bool> {
    let unbranched = ends.iter().enumerate().all(|(at, own)| {
        own.iter().all(|end| {
            ends.iter()
                .enumerate()
                .filter(|(other, _)| *other != at)
                .flat_map(|(_, other)| other)
                .filter(|other| near(*end, **other))
                .count()
                <= 1
        })
    });
    let ([first, last], rest) = ends.split_first().filter(|_| unbranched)?;
    // The first piece can be drawn either way.
    [(*first, *last), (*last, *first)]
        .into_iter()
        .find_map(|(entered, left)| {
            let mut at = left;
            for [start, stop] in rest {
                at = if near(at, *start) {
                    *stop
                } else if near(at, *stop) {
                    *start
                } else {
                    return None;
                };
            }
            Some(!rest.is_empty() && near(at, entered))
        })
}

/// Whether a described curve of a 3D sketch lies in the plane through `origin` that is normal to
/// the unit vector `normal`. `None` when its course is not known.
pub(super) fn lies_in(curve: &Value, origin: P3, normal: P3) -> Option<bool> {
    let on = |at: P3| dot(along(at, origin, -1.0), normal).abs() <= JOIN;
    if text(curve, "kind") == Some("circle") {
        // A circle drawn free has no starting direction, so it is judged by its axis.
        let center = geometry::field3(curve, "center")?;
        let axis = geometry::field3(curve, "axis")?;
        let radius = number(curve, "radius")?.abs();
        let tilt = geometry::cross(axis, normal);
        return Some(on(center) && dot(tilt, tilt).sqrt() * radius <= JOIN);
    }
    Some(samples(curve, true)?.iter().all(|(_, at)| on(*at)))
}

impl<'a> Strand<'a> {
    fn new(id: &'a str, curve: Value, space: bool) -> Option<Self> {
        let points = samples(&curve, space)?;
        Some(Self {
            id,
            curve,
            space,
            points,
        })
    }

    fn end(&self, end: End) -> Option<P3> {
        let found = if end {
            self.points.last()
        } else {
            self.points.first()
        };
        found.map(|(_, at)| *at)
    }

    /// How far `from` lies from the nearest point of the curve, or a longer distance when that
    /// is clearly more than a joint.
    fn distance(&self, from: P3) -> f64 {
        if let [(_, a), (_, b)] = self.points.as_slice() {
            let line = along(*b, *a, -1.0);
            let size = dot(line, line);
            let part = if size > 0.0 {
                (dot(along(from, *a, -1.0), line) / size).clamp(0.0, 1.0)
            } else {
                0.0
            };
            return distance(from, along(*a, line, part));
        }
        let step = self
            .points
            .iter()
            .zip(self.points.iter().skip(1))
            .map(|((_, a), (_, b))| distance(*a, *b))
            .fold(0.0, f64::max);
        let Some((at, nearest)) = self
            .points
            .iter()
            .map(|(_, sample)| distance(from, *sample))
            .enumerate()
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
        else {
            return f64::INFINITY;
        };
        if nearest > step + JOIN {
            return nearest;
        }
        // The nearest point lies between the samples on either side of the nearest one.
        let parameter = |index: usize| self.points.get(index).map(|(t, _)| *t);
        let Some(middle) = parameter(at) else {
            return nearest;
        };
        let mut low = parameter(at.saturating_sub(1)).unwrap_or(middle);
        let mut high = parameter(at + 1).unwrap_or(middle);
        let away = |t: f64| {
            point(&self.curve, self.space, t).map_or(f64::INFINITY, |sample| distance(from, sample))
        };
        for _ in 0..NARROWINGS {
            let third = (high - low) / 3.0;
            if away(low + third) <= away(high - third) {
                high -= third;
            } else {
                low += third;
            }
        }
        away((low + high) / 2.0).min(nearest)
    }
}

/// The curve that a curve joins at its start and at its end, and which end of that one it is.
type Mates = [Option<(usize, End)>; 2];

fn mate(mates: &[Mates], at: usize, end: End) -> Option<(usize, End)> {
    let [start, stop] = *mates.get(at)?;
    if end {
        stop
    } else {
        start
    }
}

/// Which ends meet. An end that meets two others, or that lies on another curve away from its
/// ends, leaves more than one way to go on.
fn mates(strands: &[Strand<'_>]) -> Result<Vec<Mates>, String> {
    const NO_ENDS: &str = "its path is a whole sketch, and the ends of one of its curves are not \
        known";
    let ends = strands
        .iter()
        .map(|strand| Some([strand.end(false)?, strand.end(true)?]))
        .collect::<Option<Vec<_>>>()
        .ok_or(NO_ENDS)?;
    let mut mates = Vec::with_capacity(strands.len());
    for (at, own) in ends.iter().enumerate() {
        let mut met: Mates = [None, None];
        for (end, slot) in own.iter().zip(&mut met) {
            for (other, ([start, stop], strand)) in ends.iter().zip(strands).enumerate() {
                if other == at {
                    continue;
                }
                let (first, last) = (near(*end, *start), near(*end, *stop));
                if (first && last) || ((first || last) && slot.is_some()) {
                    return Err("its path is a whole sketch, and more than two ends of its \
                        curves meet at one point, so the order of its curves is not known"
                        .to_owned());
                }
                if first || last {
                    *slot = Some((other, last));
                } else if strand.distance(*end) <= JOIN {
                    return Err(
                        "its path is a whole sketch, and one of its curves ends in the \
                        middle of another, so the order of its curves is not known"
                            .to_owned(),
                    );
                }
            }
        }
        mates.push(met);
    }
    Ok(mates)
}

/// Orders the ordinary curves of one sketch, each with its shape as we hand it over. `space`
/// says that they are curves of a 3D sketch.
fn order<'a>(mut curves: Vec<(&'a str, Value)>, space: bool) -> Result<Chain<'a>, String> {
    if curves.len() > MAX_CURVES {
        return Err("its path is a whole sketch with more curves than we put in order".to_owned());
    }
    if curves
        .iter()
        .any(|(_, curve)| matches!(text(curve, "kind"), None | Some("unread")))
    {
        return Err(
            "its path is a whole sketch, and the shape of one of its curves is not known"
                .to_owned(),
        );
    }
    let no_ends =
        || "its path is a whole sketch, and the ends of one of its curves are not known".to_owned();
    if curves.len() < 2 {
        let (only, curve) = curves
            .pop()
            .ok_or("its path is a whole sketch without an ordinary curve")?;
        if !is_ring(&curve) && range(&curve).is_none() {
            return Err(no_ends());
        }
        return Ok(Chain {
            curves: vec![only],
            closed: false,
        });
    }
    let beside = || {
        "its path is a whole sketch, and one of its curves is closed and joins no other".to_owned()
    };
    if curves.iter().any(|(_, curve)| is_ring(curve)) {
        return Err(beside());
    }
    let strands = curves
        .into_iter()
        .map(|(id, curve)| Strand::new(id, curve, space))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(no_ends)?;
    for strand in &strands {
        let start = strand.end(false).ok_or_else(no_ends)?;
        if strand.points.iter().all(|(_, at)| near(start, *at)) {
            return Err(
                "its path is a whole sketch, and one of its curves has no length".to_owned(),
            );
        }
        if strand.end(true).is_some_and(|end| near(start, end)) {
            return Err(beside());
        }
    }
    let mates = mates(&strands)?;
    let loose = |at: usize| {
        [false, true]
            .into_iter()
            .find(|end| mate(&mates, at, *end).is_none())
    };
    // An open chain begins at a loose end, and a closed one at any of its curves.
    let begin = (0..strands.len()).find_map(|at| Some((at, loose(at)?)));
    let closed = begin.is_none();
    let mut ordered = Vec::with_capacity(strands.len());
    let first = begin.unwrap_or((0, false));
    let mut next = Some(first);
    while let Some((at, entered)) = next {
        let strand = strands.get(at).ok_or_else(no_ends)?;
        ordered.push(strand.id);
        // A closed chain comes back to its first curve. It can be only a part of the sketch.
        next = mate(&mates, at, !entered)
            .filter(|back| *back != first && ordered.len() < strands.len());
    }
    if ordered.len() != strands.len() {
        return Err(
            "its path is a whole sketch, and its curves don't all join end to end, so the order \
            of its curves is not known"
                .to_owned(),
        );
    }
    // Two curves that cover each other meet at both ends too.
    if let ([first, second], true) = (strands.as_slice(), closed) {
        let inside = range(&first.curve)
            .and_then(|(from, to)| point(&first.curve, space, from + (to - from) * 0.38));
        if inside.is_none_or(|at| second.distance(at) <= JOIN) {
            return Err(
                "its path is a whole sketch, and two of its curves lie on each other".to_owned(),
            );
        }
    }
    Ok(Chain {
        curves: ordered,
        closed,
    })
}

/// The path along the whole sketch `sketch`. Helper curves and points are not part of it.
pub(super) fn whole<'a>(
    source: &Source<'a>,
    sketch: &str,
    space: bool,
) -> Result<Chain<'a>, String> {
    let (arena, held) = if space {
        ("spatial_sketch_entities", &source.space.curves)
    } else {
        ("sketch_entities", &source.curves)
    };
    // The projected rows read a curve whose role the source leaves open as an ordinary one, so
    // the role comes from the design itself.
    let mut helpers: BTreeMap<&str, bool> = BTreeMap::new();
    for row in rows(source.design, arena) {
        let Some(id) = text(row, "id") else { continue };
        let helper = row.get("construction").and_then(Value::as_bool);
        if let Some(helper) = helper {
            helpers.insert(id, helper);
        }
        if helper != Some(true) && text(row, "sketch") == Some(sketch) && !held.contains_key(id) {
            return Err(
                "its path is a whole sketch, and the shape of one of its curves is not known"
                    .to_owned(),
            );
        }
    }
    let mut curves = Vec::new();
    let mut open_role = false;
    for (id, row) in held {
        if text(row, "sketch") != Some(sketch) {
            continue;
        }
        let shape = row.get("geometry").unwrap_or(&Value::Null);
        let curve = if space {
            spatial::curve(shape)
        } else {
            geometry::flat_curve(shape)
        };
        if text(&curve, "kind") == Some("point") {
            continue;
        }
        let helper = helpers.get(id).copied();
        if helper != Some(true) {
            open_role |= helper.is_none();
            curves.push((*id, curve));
        }
    }
    // When only one curve can be the path, it is the path, whatever the file leaves open about it.
    if open_role && curves.len() > 1 {
        return Err(
            "its path is a whole sketch, and the file does not say whether one of its curves is a \
            helper curve"
                .to_owned(),
        );
    }
    order(curves, space)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    fn line(start: [f64; 2], end: [f64; 2]) -> Value {
        json!({"kind": "line", "start": start, "end": end})
    }

    /// An arc of radius 1.
    fn arc(center: [f64; 2], from: f64, to: f64) -> Value {
        json!({"kind": "arc", "center": center, "radius": 1.0, "from": from, "to": to})
    }

    fn flat(curves: Vec<(&'static str, Value)>) -> Result<Chain<'static>, String> {
        order(curves, false)
    }

    const QUARTER: f64 = std::f64::consts::FRAC_PI_2;

    #[test]
    fn a_chain_listed_out_of_order_is_put_in_order_from_a_loose_end() {
        // Along x, up along y, and back: the middle piece comes first in the sketch.
        let out = flat(vec![
            ("a", line([5.0, 0.0], [5.0, 5.0])),
            ("b", line([5.0, 5.0], [0.0, 5.0])),
            ("c", line([0.0, 0.0], [5.0, 0.0])),
        ])
        .unwrap();
        assert_eq!(out.curves, ["b", "a", "c"]);
        assert!(!out.closed);
    }

    #[test]
    fn a_curve_drawn_against_the_chain_keeps_its_place() {
        // The arc from (5, 0) to (6, 1) runs with the chain, and the last line against it.
        let out = flat(vec![
            ("a", line([0.0, 0.0], [5.0, 0.0])),
            ("b", arc([5.0, 1.0], 3.0 * QUARTER, 4.0 * QUARTER)),
            ("c", line([6.0, 9.0], [6.0, 1.0])),
        ])
        .unwrap();
        assert_eq!(out.curves, ["a", "b", "c"]);
        assert!(!out.closed);
    }

    #[test]
    fn a_closed_chain_says_it_is_closed() {
        let out = flat(vec![
            ("a", line([0.0, 0.0], [5.0, 0.0])),
            ("b", line([0.0, 5.0], [0.0, 0.0])),
            ("c", line([5.0, 0.0], [0.0, 5.0])),
        ])
        .unwrap();
        assert_eq!(out.curves, ["a", "c", "b"]);
        assert!(out.closed);
        // Two curves can close too: a half circle and its chord.
        let half = arc([0.0, 0.0], 0.0, 2.0 * QUARTER);
        let out = flat(vec![("a", half), ("b", line([1.0, 0.0], [-1.0, 0.0]))]).unwrap();
        assert!(out.closed);
    }

    #[test]
    fn a_branch_a_gap_and_a_touch_are_refused_each_with_its_reason() {
        let first = || ("a", line([0.0, 0.0], [5.0, 0.0]));
        let refused = |others: Vec<(&'static str, Value)>| {
            let mut curves = vec![first()];
            curves.extend(others);
            flat(curves).unwrap_err()
        };
        let why = refused(vec![
            ("b", line([5.0, 0.0], [5.0, 5.0])),
            ("c", line([5.0, 0.0], [9.0, 0.0])),
        ]);
        assert!(why.contains("more than two ends"), "{why}");
        let why = refused(vec![("b", line([5.0, 0.01], [5.0, 5.0]))]);
        assert!(why.contains("join end to end"), "{why}");
        let why = refused(vec![("b", line([2.0, 0.0], [2.0, 5.0]))]);
        assert!(why.contains("in the middle"), "{why}");
        // The line ends on the arc between two of the points the arc is measured in.
        let on = 0.7123_f64;
        let why = refused(vec![
            ("b", arc([5.0, 1.0], 3.0 * QUARTER, 6.0 * QUARTER)),
            ("c", line([9.0, 9.0], [5.0 + on.cos(), 1.0 + on.sin()])),
        ]);
        assert!(why.contains("in the middle"), "{why}");
    }

    #[test]
    fn a_ring_beside_a_chain_and_two_rings_are_refused() {
        let circle = json!({"kind": "circle", "center": [9.0, 9.0], "radius": 1.0});
        let why = flat(vec![
            ("a", line([0.0, 0.0], [5.0, 0.0])),
            ("b", circle.clone()),
        ])
        .unwrap_err();
        assert!(why.contains("closed and joins no other"), "{why}");
        // On its own, a circle is a path.
        assert_eq!(flat(vec![("b", circle)]).unwrap().curves, ["b"]);
        let pair = |ids: [&'static str; 2], x: f64| {
            [
                (ids[0], arc([x, 0.0], 0.0, 2.0 * QUARTER)),
                (ids[1], arc([x, 0.0], 2.0 * QUARTER, 4.0 * QUARTER)),
            ]
        };
        let mut two = Vec::from(pair(["a", "b"], 0.0));
        two.extend(pair(["c", "d"], 9.0));
        let why = flat(two).unwrap_err();
        assert!(why.contains("join end to end"), "{why}");
    }

    #[test]
    fn curves_without_a_shape_a_length_or_ends_are_refused() {
        let refused = |curve: Value| {
            flat(vec![("a", line([0.0, 0.0], [5.0, 0.0])), ("b", curve)]).unwrap_err()
        };
        assert!(refused(json!({"kind": "unread"})).contains("shape"));
        assert!(refused(
            json!({"kind": "infinite_line", "through": [5.0, 0.0], "direction": [0.0, 1.0]})
        )
        .contains("ends"));
        assert!(refused(line([5.0, 0.0], [5.0, 0.0])).contains("no length"));
        assert!(refused(line([0.0, 0.0], [5.0, 0.0])).contains("lie on each other"));
        assert!(flat(Vec::new())
            .unwrap_err()
            .contains("without an ordinary"));
        let many = vec![("a", line([0.0, 0.0], [5.0, 0.0])); MAX_CURVES + 1];
        assert!(flat(many).unwrap_err().contains("more curves"));
    }

    #[test]
    fn arcs_of_conics_join_a_chain() {
        // At t the parabola is at (t² / 8, t), and the hyperbola at (cosh t, 5 + sinh t).
        let parabola = json!({"kind": "parabola", "vertex": [0.0, 0.0], "axis_angle": 0.0,
            "focal_length": 2.0, "from": 0.0, "to": 4.0});
        let hyperbola = json!({"kind": "hyperbola", "center": [0.0, 5.0], "major_angle": 0.0,
            "major_radius": 1.0, "minor_radius": 1.0, "from": 0.0, "to": 1.0});
        let out = flat(vec![
            ("a", line([2.0, 4.0], [1.0, 5.0])),
            ("b", parabola),
            ("c", hyperbola),
        ])
        .unwrap();
        assert_eq!(out.curves, ["b", "a", "c"]);
        // A quarter turn puts the axis along y, so the end at t = 4 is (-4, 2).
        let turned = json!({"kind": "parabola", "vertex": [0.0, 0.0], "axis_angle": QUARTER,
            "focal_length": 2.0, "from": 0.0, "to": 4.0});
        let end = ends(&turned, false).unwrap()[1];
        assert!(near(end, [-4.0, 2.0, 0.0]), "{end:?}");
    }

    #[test]
    fn pieces_are_in_order_when_each_goes_on_where_the_last_one_ended() {
        let at = |x: f64, y: f64| [x, y, 0.0];
        let (a, b, c) = (
            [at(5.0, 0.0), at(0.0, 0.0)],
            [at(5.0, 0.0), at(5.0, 5.0)],
            [at(0.0, 5.0), at(5.0, 5.0)],
        );
        assert_eq!(listed_in_order(&[a, b, c]), Some(false));
        assert_eq!(listed_in_order(&[a, c, b]), None);
        let back = [at(0.0, 0.0), at(0.0, 5.0)];
        assert_eq!(listed_in_order(&[a, b, c, back]), Some(true));
        assert_eq!(listed_in_order(&[a]), Some(false));
        assert_eq!(listed_in_order(&[]), None);
        // A third piece at one of the joints leaves more than one order.
        let branch = [at(5.0, 0.0), at(9.0, 0.0)];
        assert_eq!(listed_in_order(&[a, b, branch]), None);
        assert!(both_ends_meet(a, [at(0.0, 0.0), at(5.0, 0.0)]));
        assert!(!both_ends_meet(a, b));
    }

    #[test]
    fn a_curve_in_a_plane_keeps_its_whole_course_there() {
        let up = [0.0, 0.0, 1.0];
        let origin = [3.0, 3.0, 2.0];
        let circle = |axis: P3| {
            json!({"kind": "circle", "center": [0.0, 0.0, 2.0], "axis": axis,
            "radius": 4.0})
        };
        assert_eq!(lies_in(&circle(up), origin, up), Some(true));
        assert_eq!(lies_in(&circle([0.0, 0.0, -1.0]), origin, up), Some(true));
        assert_eq!(lies_in(&circle([1.0, 0.0, 0.0]), origin, up), Some(false));
        // Both ends of this half circle lie in the plane, and its middle doesn't.
        let half = json!({"kind": "arc", "center": [0.0, 0.0, 2.0], "axis": [0.0, 1.0, 0.0],
            "x_axis": [1.0, 0.0, 0.0], "radius": 4.0, "from": 0.0, "to": 2.0 * QUARTER});
        assert_eq!(lies_in(&half, origin, up), Some(false));
        assert_eq!(lies_in(&json!({"kind": "unread"}), origin, up), None);
    }

    #[test]
    fn a_chain_in_space_joins_lines_arcs_and_splines() {
        let line = |start: P3, end: P3| json!({"kind": "line", "start": start, "end": end});
        // A quarter turn in the plane of x and z, from (5, 0, 0) to (6, 0, 1).
        let bend = json!({"kind": "arc", "center": [5.0, 0.0, 1.0], "axis": [0.0, -1.0, 0.0],
            "x_axis": [0.0, 0.0, -1.0], "radius": 1.0, "from": 0.0, "to": QUARTER});
        let spline = json!({"kind": "spline", "degree": 1, "knots": [0.0, 0.0, 1.0, 1.0],
            "poles": [[6.0, 4.0, 9.0], [6.0, 0.0, 9.0]], "periodic": false});
        let curves = |rise: f64| {
            vec![
                ("a", spline.clone()),
                ("b", line([0.0, 0.0, 0.0], [5.0, 0.0, 0.0])),
                ("c", line([6.0, 0.0, rise], [6.0, 0.0, 9.0])),
                ("d", bend.clone()),
            ]
        };
        assert_eq!(
            order(curves(1.0), true).unwrap().curves,
            ["a", "c", "d", "b"]
        );
        // In space, two ends that only look joined from above are apart.
        assert!(order(curves(2.0), true)
            .unwrap_err()
            .contains("join end to end"));
    }
}
