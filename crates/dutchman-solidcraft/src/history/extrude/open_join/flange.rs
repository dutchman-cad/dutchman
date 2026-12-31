//! The section of a base contour flange, as material an open profile join can close on.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::history::sheet::{travel, walked_chain};
use crate::history::sketch::{number, Mapped};

type P = [f64; 2];

const TOLERANCE: f64 = 1e-7;

pub(super) fn is_contour_flange(row: &Value) -> bool {
    crate::history::operation_kind(row) == Some("sheet_metal_contour_flange")
}

/// A base contour flange seen across its sweep: its section in the coordinates of its written
/// sketch, that sketch's frame, and the two ends of its width, measured along its direction.
pub(super) struct Flange<'a> {
    /// Origin, x, y and normal.
    pub(super) frame: [[f64; 3]; 4],
    pub(super) direction: &'a Value,
    pub(super) width: (f64, f64),
    pub(super) rows: Vec<Value>,
}

/// `None` for an attached flange and for a section that is not one chain of lines on a stated
/// side with a stated thickness and bend radius.
pub(super) fn read<'a>(row: &'a Value, sketches: &BTreeMap<String, Mapped>) -> Option<Flange<'a>> {
    let definition = crate::history::operation(row).get("construction")?;
    if definition
        .get("edges")
        .is_some_and(|edges| !edges.is_null())
    {
        return None;
    }
    let profile = definition.get("profile")?;
    if profile.get("kind")?.as_str()? != "sketch_entities" {
        return None;
    }
    let sketch = sketches.get(profile.pointer("/value/sketch")?.as_str()?)?;
    let listed = profile.pointer("/value/entities")?.as_array()?;
    let right = match definition.get("side")?.as_str()? {
        "right" => true,
        "left" => false,
        _ => return None,
    };
    let thickness = number(definition.get("thickness")).filter(|t| *t > 0.0)?;
    let radius = number(definition.get("inside_radius")).filter(|r| *r >= 0.0)?;
    Some(Flange {
        frame: [sketch.origin, sketch.x_dir, sketch.y_dir, sketch.normal],
        direction: definition.get("direction")?,
        width: travel(definition.get("extent")?).ok()?,
        rows: section(&corners(sketch, listed)?, right, thickness, radius)?,
    })
}

/// The corners of the listed lines, in the order and direction the flange itself is written in,
/// so that its stated side means the same here.
fn corners(sketch: &Mapped, listed: &[Value]) -> Option<Vec<P>> {
    let at = |index: usize| sketch.points.get(index).map(|(_, at)| *at);
    let mut points = Vec::new();
    for (curve, _, from, to) in walked_chain(sketch, listed).ok()? {
        if curve.kind != "line" || !curve.pieces.is_empty() {
            return None;
        }
        if points.is_empty() {
            points.push(at(from)?);
        }
        points.push(at(to)?);
    }
    Some(points)
}

/// The closed section of a sheet of `thickness` on one side of the chain through `points`, with
/// a bend of inside radius `radius` at each corner.
fn section(points: &[P], right: bool, thickness: f64, radius: f64) -> Option<Vec<Value>> {
    let segments = points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(a, b)| {
            let d = [b[0] - a[0], b[1] - a[1]];
            let length = d[0].hypot(d[1]);
            (length > TOLERANCE).then(|| ([d[0] / length, d[1] / length], length))
        })
        .collect::<Option<Vec<_>>>()?;
    // From the profile face to the other face of the sheet.
    let across = |d: P| {
        let sign = if right { 1.0 } else { -1.0 };
        [sign * d[1] * thickness, -sign * d[0] * thickness]
    };
    let add = |a: P, b: P| [a[0] + b[0], a[1] + b[1]];
    let along = |a: P, d: P, t: f64| [a[0] + d[0] * t, a[1] + d[1] * t];
    let same = |a: P, b: P| (a[0] - b[0]).hypot(a[1] - b[1]) <= TOLERANCE;
    let line = |a: P, b: P| {
        json!({"geometry":{"kind":"line",
            "start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}}})
    };
    let arc = |center: P, from: P, radius: f64, turn: f64| {
        let start = (from[1] - center[1]).atan2(from[0] - center[0]);
        json!({"geometry":{"kind":"arc","center":{"u":center[0],"v":center[1]},
            "radius":radius,"start_angle":start,"end_angle":start + turn}})
    };
    let (mut near_face, mut far_face) = (Vec::new(), Vec::new());
    let (first, _) = *segments.first()?;
    let mut from = *points.first()?;
    let mut far_from = add(from, across(first));
    near_face.push(line(from, far_from));
    // What each segment has left after the bend at its start.
    let mut used = 0.0;
    for (corner, pair) in points.iter().skip(1).zip(segments.windows(2)) {
        let &[(d, length), (next, _)] = pair else {
            return None;
        };
        let cross = d[0] * next[1] - d[1] * next[0];
        let turn = cross.atan2(d[0] * next[0] + d[1] * next[1]);
        if turn.abs() < 1e-6 || turn.abs() > std::f64::consts::PI - 1e-6 {
            return None;
        }
        // A sheet on the right is outside a left turn.
        let outside = right == (turn > 0.0);
        let (inner, outer) = (radius, radius + thickness);
        let (on_profile, on_far) = if outside {
            (inner, outer)
        } else {
            (outer, inner)
        };
        let setback = on_profile * (turn.abs() * 0.5).tan();
        if used + setback > length + TOLERANCE {
            return None;
        }
        used = setback;
        let (begin, finish) = (along(*corner, d, -setback), along(*corner, next, setback));
        let towards = turn.signum() * on_profile;
        let center = [begin[0] - d[1] * towards, begin[1] + d[0] * towards];
        let (far_begin, far_finish) = (add(begin, across(d)), add(finish, across(next)));
        if !same(from, begin) {
            near_face.push(line(from, begin));
        }
        if !same(far_from, far_begin) {
            far_face.push(line(far_from, far_begin));
        }
        if on_profile > TOLERANCE {
            near_face.push(arc(center, begin, on_profile, turn));
        }
        if on_far > TOLERANCE {
            far_face.push(arc(center, far_begin, on_far, turn));
        }
        (from, far_from) = (finish, far_finish);
    }
    let (last, length) = *segments.last()?;
    if used > length + TOLERANCE {
        return None;
    }
    let end = *points.last()?;
    let far_end = add(end, across(last));
    if !same(from, end) {
        near_face.push(line(from, end));
    }
    if !same(far_from, far_end) {
        far_face.push(line(far_from, far_end));
    }
    near_face.push(line(end, far_end));
    near_face.append(&mut far_face);
    Some(near_face)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::open_region::{Region, Stock};

    /// An L from (0, 10) down to the origin and right to (10, 0), 1 thick with bends of 2.
    fn corner(right: bool) -> Region {
        let points = [[0.0, 10.0], [0.0, 0.0], [10.0, 0.0]];
        Region::read(&section(&points, right, 1.0, 2.0).unwrap(), |p| p).unwrap()
    }
    #[test]
    fn a_sheet_inside_the_turn_bends_at_the_inside_radius_on_its_far_face() {
        // Travel turns left, so the left side is inside: faces x = 0 and x = 1, outer radius 3.
        let region = corner(false);
        assert!(region.holds_segment([0.5, 8.0], [0.5, 4.0]));
        assert!(region.holds_segment([4.0, 0.5], [9.0, 0.5]));
        // The bend's center is (3, 3): the sharp corner is empty, the arc between 2 and 3 is not.
        assert!(!region.holds_segment([0.2, 0.2], [0.3, 0.3]));
        let at = 3.0 - 2.5 * std::f64::consts::FRAC_1_SQRT_2;
        assert!(region.holds_segment([at, at], [at, at]));
        // A ray from inside the turn meets the far face first.
        assert!((region.reach([5.0, 8.0], [-1.0, 0.0]).unwrap() - 4.0).abs() < 1e-9);
    }

    #[test]
    fn a_sheet_outside_the_turn_bends_at_the_inside_radius_on_the_profile() {
        // Faces x = 0 and x = -1, inner radius 2 about (2, 2).
        let region = corner(true);
        assert!(region.holds_segment([-0.5, 8.0], [-0.5, 3.0]));
        assert!(!region.holds_segment([0.5, 8.0], [0.5, 3.0]));
        assert!((region.reach([5.0, 8.0], [-1.0, 0.0]).unwrap() - 5.0).abs() < 1e-9);
        let at = 2.0 - 2.5 * std::f64::consts::FRAC_1_SQRT_2;
        assert!(region.holds_segment([at, at], [at, at]));
    }

    #[test]
    fn a_leg_shorter_than_its_bend_has_no_section() {
        let points = [[0.0, 2.0], [0.0, 0.0], [10.0, 0.0]];
        assert!(section(&points, false, 1.0, 2.0).is_none());
    }
}
