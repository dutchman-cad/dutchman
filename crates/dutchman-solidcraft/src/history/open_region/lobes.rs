//! Where the extensions of a cut's open profile meet a second, separate part of the body.
//!
//! An extension leaves a flat wall in the material it passes. The edges of the replayed result
//! that lie on that wall outline it: an outline that starts beyond the first exit from the body
//! belongs to another part of it.
use serde_json::Value;

use super::{add, cross, dot, mul, sub, P};
use crate::verify::ReplayedEdge;

/// How far a replayed point may be from a wall, or from another point it meets, in millimeters.
const ON_WALL: f64 = 1e-4;
/// The edges on one wall that are compared pair by pair, at most.
const WALL_EDGES: usize = 4_000;

/// An extension that meets a second part of the body, with the place between the two parts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stop {
    from: P,
    along: P,
    /// The distance from the profile's end; `None` when no straight line separates the parts.
    at: Option<f64>,
}

struct Frame {
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
}

impl Frame {
    fn read(bounds: &Value) -> Option<Self> {
        let read = |key: &str| -> Option<[f64; 3]> {
            let vector: [f64; 3] = serde_json::from_value(bounds.get(key)?.clone()).ok()?;
            vector.iter().all(|v| v.is_finite()).then_some(vector)
        };
        Some(Self {
            origin: read("origin")?,
            x: read("x")?,
            y: read("y")?,
        })
    }

    /// The point in the sketch plane, and its height over that plane.
    fn local(&self, [px, py, pz]: [f64; 3]) -> (P, f64) {
        let [ox, oy, oz] = self.origin;
        let [ax, ay, az] = self.x;
        let [bx, by, bz] = self.y;
        let (dx, dy, dz) = (px - ox, py - oy, pz - oz);
        (
            [dx * ax + dy * ay + dz * az, dx * bx + dy * by + dz * bz],
            dx * (ay * bz - az * by) + dy * (az * bx - ax * bz) + dz * (ax * by - ay * bx),
        )
    }
}

/// An edge on a wall: its start, middle, and end as distance along the extension and height.
#[derive(Clone, Copy)]
struct WallEdge {
    points: [P; 3],
    /// The body had the same edge before the cut.
    kept: bool,
}

impl WallEdge {
    fn touches(&self, other: &Self) -> bool {
        let [a, _, b] = self.points;
        let [c, _, d] = other.points;
        [a, b].iter().any(|p| meets(*p, c) || meets(*p, d))
    }
}

fn meets(a: P, b: P) -> bool {
    let [x, y] = sub(a, b);
    x.hypot(y) <= ON_WALL
}

fn wall_edge(edge: &ReplayedEdge, frame: &Frame, from: P, along: P) -> Option<WallEdge> {
    let on = |point: [f64; 3]| -> Option<P> {
        let (at, height) = frame.local(point);
        let offset = sub(at, from);
        (cross(along, offset).abs() <= ON_WALL).then(|| [dot(along, offset), height])
    };
    Some(WallEdge {
        points: [on(edge.start)?, on(edge.mid)?, on(edge.end)?],
        kept: false,
    })
}

/// One connected outline on a wall.
struct Part {
    low: P,
    high: P,
}

impl Part {
    fn of(edges: &[WallEdge]) -> Self {
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for point in edges.iter().flat_map(|edge| edge.points) {
            for ((lo, hi), value) in low.iter_mut().zip(&mut high).zip(point) {
                *lo = lo.min(value);
                *hi = hi.max(value);
            }
        }
        Self { low, high }
    }
    fn begins(&self) -> f64 {
        let [begins, _] = self.low;
        begins
    }
    fn ends(&self) -> f64 {
        let [ends, _] = self.high;
        ends
    }
    /// An opening in a wall has its own outline inside the outline of the wall.
    fn inside(&self, other: &Self) -> bool {
        self.low
            .iter()
            .zip(other.low)
            .all(|(own, limit)| *own >= limit - ON_WALL)
            && self
                .high
                .iter()
                .zip(other.high)
                .all(|(own, limit)| *own <= limit + ON_WALL)
    }
}

/// The connected outlines on a wall that the cut made. A flat face that was there before the
/// cut can lie in the same plane; its outline is not a wall of the cut.
fn parts(edges: Vec<WallEdge>) -> Vec<Part> {
    let mut groups: Vec<Vec<WallEdge>> = Vec::new();
    for edge in edges {
        let (touching, mut apart): (Vec<_>, Vec<_>) = groups
            .into_iter()
            .partition(|group| group.iter().any(|other| other.touches(&edge)));
        let mut group: Vec<WallEdge> = touching.into_iter().flatten().collect();
        group.push(edge);
        apart.push(group);
        groups = apart;
    }
    groups
        .iter()
        .filter(|group| group.iter().any(|edge| !edge.kept))
        .map(|group| Part::of(group))
        .collect()
}

/// Every extension of an open profile cut that meets a second part of the body. `bounds` is the
/// cut's region; `before` and `after` are the edges of the bodies on both sides of the cut.
/// Without such an extension, a cut that stops at the first exit from the body and a cut that
/// runs on leave the same solid.
pub(crate) fn second_parts(
    bounds: &Value,
    before: &[ReplayedEdge],
    after: &[ReplayedEdge],
) -> Result<Vec<Stop>, String> {
    let unknown = "the extensions of the open profile are not known";
    let frame = Frame::read(bounds).ok_or(unknown)?;
    // Only flat walls are compared.
    if bounds.get("round").and_then(Value::as_bool) == Some(true) {
        return Err("an extension of the open profile follows a circle".to_owned());
    }
    let extensions: Vec<[P; 2]> =
        serde_json::from_value(bounds.get("extensions").cloned().ok_or(unknown)?)
            .map_err(|_| unknown.to_owned())?;
    let mut stops = Vec::new();
    for [from, to] in extensions {
        let step = sub(to, from);
        let length = dot(step, step).sqrt();
        if !length.is_finite() {
            return Err(unknown.to_owned());
        }
        if length <= ON_WALL {
            continue;
        }
        let along = mul(step, 1.0 / length);
        let on_wall = |edges: &[ReplayedEdge]| -> Result<Vec<WallEdge>, String> {
            let found: Vec<_> = edges
                .iter()
                .filter_map(|edge| wall_edge(edge, &frame, from, along))
                .collect();
            if found.len() > WALL_EDGES {
                return Err("the wall of the cut has too many edges to compare".to_owned());
            }
            Ok(found)
        };
        let old = on_wall(before)?;
        let mut edges = on_wall(after)?;
        for edge in &mut edges {
            let [a, m, b] = edge.points;
            edge.kept = old.iter().any(|other| {
                let [c, n, d] = other.points;
                meets(m, n) && ((meets(a, c) && meets(b, d)) || (meets(a, d) && meets(b, c)))
            });
        }
        // What begins at or before the profile's end is the part the profile was drawn on.
        let (reached, mut rest): (Vec<_>, Vec<_>) = parts(edges)
            .into_iter()
            .partition(|part| part.begins() <= ON_WALL);
        rest.retain(|part| !reached.iter().any(|wall| part.inside(wall)));
        if rest.is_empty() {
            continue;
        }
        let exit = reached.iter().map(Part::ends).fold(0.0_f64, f64::max);
        let next = rest.iter().map(Part::begins).fold(f64::INFINITY, f64::min);
        stops.push(Stop {
            from,
            along,
            at: (next - exit > ON_WALL).then_some((exit + next) / 2.0),
        });
    }
    Ok(stops)
}

/// The helper rectangle `corners`, turned along the first stop and ended at every stop. `None`
/// when a stop has no place, runs at a slant to the first, or would cut off a point of `profile`.
pub(in crate::history) fn narrowed(
    corners: [P; 4],
    stops: &[Stop],
    profile: &[P],
) -> Option<[P; 4]> {
    let along = stops.first()?.along;
    let [dx, dy] = along;
    let axes = [along, [-dy, dx]];
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for corner in corners {
        for ((lo, hi), axis) in low.iter_mut().zip(&mut high).zip(axes) {
            let at = dot(corner, axis);
            *lo = lo.min(at);
            *hi = hi.max(at);
        }
    }
    for stop in stops {
        let end = add(stop.from, mul(stop.along, stop.at?));
        let mut placed = false;
        for ((lo, hi), axis) in low.iter_mut().zip(&mut high).zip(axes) {
            let direction = dot(stop.along, axis);
            let at = dot(end, axis);
            if direction > 1.0 - 1e-9 {
                *hi = hi.min(at);
                placed = true;
            } else if direction < 1e-9 - 1.0 {
                *lo = lo.max(at);
                placed = true;
            }
        }
        if !placed {
            return None;
        }
    }
    let holds = |point: &P| {
        low.iter().zip(high).zip(axes).all(|((lo, hi), axis)| {
            let at = dot(*point, axis);
            at > lo + ON_WALL && at < hi - ON_WALL
        })
    };
    if !profile.iter().all(holds) {
        return None;
    }
    let [left, bottom] = low;
    let [right, top] = high;
    let [u, v] = axes;
    Some(
        [[left, bottom], [right, bottom], [right, top], [left, top]]
            .map(|[a, b]| add(mul(u, a), mul(v, b))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edge(start: [f64; 3], end: [f64; 3]) -> ReplayedEdge {
        let [a, b, c] = start;
        let [d, e, f] = end;
        ReplayedEdge {
            start,
            end,
            mid: [(a + d) / 2.0, (b + e) / 2.0, (c + f) / 2.0],
            length: 1.0,
            name: String::new(),
            index: None,
            circle: None,
            trace: Vec::new(),
        }
    }

    /// The outline of a wall at Y = 8 from `a` to `b` in X and from `low` to `high` in Z.
    fn wall([a, b]: [f64; 2], [low, high]: [f64; 2]) -> Vec<ReplayedEdge> {
        let corners = [[a, 8.0, low], [b, 8.0, low], [b, 8.0, high], [a, 8.0, high]];
        (0..4)
            .map(|i| edge(corners[i], corners[(i + 1) % 4]))
            .collect()
    }

    /// A line drawn from X = 0.5 to X = 1.5 at Y = 8, extended to X = -5 and X = 15.
    fn bounds() -> Value {
        json!({"origin": [0.0, 0.0, 0.0], "x": [1.0, 0.0, 0.0], "y": [0.0, 1.0, 0.0],
            "extensions": [[[0.5, 8.0], [-5.0, 8.0]], [[1.5, 8.0], [15.0, 8.0]]]})
    }

    #[test]
    fn a_second_leg_of_a_u_stops_the_extension_between_the_legs() {
        let mut after = wall([0.0, 2.0], [0.0, 10.0]);
        after.extend(wall([8.0, 10.0], [0.0, 10.0]));
        let stops = second_parts(&bounds(), &[], &after).unwrap();
        assert_eq!(
            stops,
            vec![Stop {
                from: [1.5, 8.0],
                along: [1.0, 0.0],
                at: Some(3.5),
            }]
        );
    }

    #[test]
    fn a_profile_that_ends_on_the_face_of_the_first_leg_still_finds_the_second() {
        let mut bounds = bounds();
        bounds["extensions"][1][0][0] = json!(2.0);
        let mut after = wall([0.0, 2.0], [0.0, 10.0]);
        after.extend(wall([8.0, 10.0], [0.0, 10.0]));
        let stops = second_parts(&bounds, &[], &after).unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].at, Some(3.0));
    }

    #[test]
    fn one_wall_has_no_second_part() {
        for end in [4.0, 10.0] {
            let after = wall([0.0, end], [0.0, 10.0]);
            assert_eq!(second_parts(&bounds(), &[], &after), Ok(Vec::new()));
        }
        // An opening through the wall is part of it.
        let mut after = wall([0.0, 10.0], [0.0, 10.0]);
        after.extend(wall([4.0, 6.0], [4.0, 6.0]));
        assert_eq!(second_parts(&bounds(), &[], &after), Ok(Vec::new()));
    }

    #[test]
    fn a_face_from_before_the_cut_in_the_same_plane_is_no_second_part() {
        let ledge = wall([8.0, 10.0], [0.0, 10.0]);
        let mut after = wall([0.0, 2.0], [0.0, 10.0]);
        after.extend(ledge.iter().cloned());
        assert_eq!(second_parts(&bounds(), &ledge, &after), Ok(Vec::new()));
    }

    #[test]
    fn a_part_at_another_height_has_no_place_to_stop() {
        let mut after = wall([0.0, 4.0], [0.0, 4.0]);
        after.extend(wall([3.0, 6.0], [6.0, 10.0]));
        let stops = second_parts(&bounds(), &[], &after).unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].at, None);
        let corners = [[-5.0, -5.0], [15.0, -5.0], [15.0, 15.0], [-5.0, 15.0]];
        assert_eq!(narrowed(corners, &stops, &[[1.0, 8.0]]), None);
    }

    #[test]
    fn unknown_extensions_are_not_taken_for_a_single_part() {
        let mut bounds = bounds();
        bounds.as_object_mut().unwrap().remove("extensions");
        assert!(second_parts(&bounds, &[], &[]).is_err());
    }

    #[test]
    fn the_narrowed_rectangle_ends_at_the_stop_and_holds_the_profile() {
        let corners = [[-5.0, -5.0], [15.0, -5.0], [15.0, 15.0], [-5.0, 15.0]];
        let stop = |from: P, along: P, at: f64| Stop {
            from,
            along,
            at: Some(at),
        };
        let right = stop([1.5, 8.0], [1.0, 0.0], 3.5);
        let profile = [[0.5, 8.0], [1.5, 8.0]];
        assert_eq!(
            narrowed(corners, std::slice::from_ref(&right), &profile),
            Some([[-5.0, -5.0], [5.0, -5.0], [5.0, 15.0], [-5.0, 15.0]])
        );
        // The profile reaches past the stop, so the rectangle would cut it.
        assert_eq!(
            narrowed(corners, std::slice::from_ref(&right), &[[7.0, 8.0]]),
            None
        );
        // Two stops at a slant do not end one rectangle.
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let slanted = stop([0.5, 8.0], [-half, half], 2.0);
        assert_eq!(narrowed(corners, &[right, slanted], &profile), None);
    }
}
