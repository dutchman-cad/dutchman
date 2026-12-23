//! Round holes, rods, and rounded edges as true cylinders.
//!
//! The reader names the flat strips that stand for one cylinder. Here each cylinder is checked
//! against the faces of its shell, and what takes the place of its strips is worked out before
//! anything is written. One that fails a check stays as flat strips, whole.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface};
use cadmpeg_ir::math::Vector3;
use dutchman_skp::{Cylinder, Face, Point};

use super::{minus, normal, point};

/// How far a corner may be from its arc, and an arc from the plane of the face beside it, in
/// millimeters.
const OFF: f64 = 1e-3;

/// A corner by its exact position.
type Corner = [u64; 3];

pub(super) fn corner(at: Point) -> Corner {
    // Adding zero makes the two zeros one.
    at.map(|value| (value + 0.0).to_bits())
}

/// An arc that takes the place of straight sides, running counterclockwise about its axis.
#[derive(Clone, Copy)]
pub(super) struct Arc {
    pub(super) circle: CircleCurve,
    pub(super) ends: [Point; 2],
    pub(super) range: [f64; 2],
}

/// A face on a cylinder.
pub(super) struct RoundFace {
    pub(super) surface: CylinderSurface,
    /// The strip the surface is named after, as the two halves of a full cylinder share it.
    pub(super) named_after: usize,
    pub(super) outward: bool,
    /// Its corners in order. The straight sides along the rims are arcs.
    pub(super) outer: Vec<Point>,
}

/// One edge of a loop: from one corner to another, along an arc, forward or backward, or straight.
#[derive(Clone, Copy)]
pub(super) struct Span {
    pub(super) start: Point,
    pub(super) end: Point,
    pub(super) arc: Option<(usize, bool)>,
}

/// What takes the place of flat strips in one shell.
#[derive(Default)]
pub(super) struct Rounds {
    /// How many cylinders there are.
    pub(super) count: usize,
    pub(super) arcs: Vec<Arc>,
    /// The strips that are gone.
    strips: HashSet<usize>,
    /// Each round face, by the first of its strips.
    faces: HashMap<usize, RoundFace>,
    /// The arc along each straight side, by its two corners, and whether it runs that way.
    sides: HashMap<(Corner, Corner), (usize, bool)>,
}

impl Rounds {
    /// The cylinders of one shell that pass every check. `faces` are those of the shell, and the
    /// first is number `start` of its body.
    pub(super) fn of(
        faces: &[Face],
        start: usize,
        closed: bool,
        cylinders: &[&Cylinder],
    ) -> Rounds {
        let mut rounds = Rounds::default();
        let own: Vec<(&Cylinder, Vec<usize>)> = cylinders
            .iter()
            .filter_map(|&cylinder| {
                let strips = cylinder.faces.iter().map(|&face| {
                    let at = face.checked_sub(start)?;
                    (at < faces.len()).then_some(at)
                });
                Some((cylinder, strips.collect::<Option<Vec<_>>>()?))
            })
            .collect();
        if own.is_empty() {
            return rounds;
        }
        let around = Around::new(faces, &own);
        for (cylinder, strips) in &own {
            if let Some(plan) = plan(cylinder, strips, faces, &around, closed) {
                rounds.take(plan);
            }
        }
        rounds
    }

    fn take(&mut self, plan: Plan) {
        self.count += 1;
        self.strips.extend(plan.strips);
        self.faces.extend(plan.faces);
        for (arc, sides) in plan.arcs {
            let number = self.arcs.len();
            self.arcs.push(arc);
            for (a, b) in sides {
                self.sides.insert((a, b), (number, true));
                self.sides.insert((b, a), (number, false));
            }
        }
    }

    pub(super) fn is_strip(&self, face: usize) -> bool {
        self.strips.contains(&face)
    }

    /// The round face that stands where this strip was, if it is the first one of a face.
    pub(super) fn take_face(&mut self, strip: usize) -> Option<RoundFace> {
        self.faces.remove(&strip)
    }

    /// The edges of a loop through `corners`, with the sides along one arc as one edge.
    pub(super) fn spans(&self, corners: &[Point]) -> Vec<Span> {
        let next = corners.iter().cycle().skip(1);
        let mut sides: Vec<Span> = corners
            .iter()
            .zip(next)
            .map(|(&start, &end)| Span {
                start,
                end,
                arc: self.side(start, end),
            })
            .collect();
        // The loop may start in the middle of an arc.
        let mut before = sides.last().and_then(|side| side.arc);
        let first = sides.iter().position(|side| {
            let starts = side.arc.is_none() || side.arc != before;
            before = side.arc;
            starts
        });
        sides.rotate_left(first.unwrap_or(0));
        let mut spans: Vec<Span> = Vec::with_capacity(sides.len());
        for side in sides {
            match spans.last_mut() {
                Some(last) if side.arc.is_some() && last.arc == side.arc => last.end = side.end,
                _ => spans.push(side),
            }
        }
        spans
    }

    fn side(&self, start: Point, end: Point) -> Option<(usize, bool)> {
        if self.sides.is_empty() {
            return None;
        }
        self.sides.get(&(corner(start), corner(end))).copied()
    }
}

/// The faces of a shell, and what is around the corners of its cylinders.
struct Around {
    /// The plane of each face: its normal and a point on it. None for a face that is left out, or
    /// that has two corners in one place, one after the other.
    planes: Vec<Option<(Vector3, Point)>>,
    /// The faces that use each side between two rim corners, in that direction.
    sides: HashMap<(Corner, Corner), Vec<usize>>,
    /// The corners that each rim corner has an edge to.
    joined: HashMap<Corner, BTreeSet<Corner>>,
    /// How many times a face is a strip of a cylinder.
    strips: HashMap<usize, usize>,
}

impl Around {
    fn new(faces: &[Face], cylinders: &[(&Cylinder, Vec<usize>)]) -> Around {
        let mut around = Around {
            planes: Vec::with_capacity(faces.len()),
            sides: HashMap::new(),
            joined: HashMap::new(),
            strips: HashMap::new(),
        };
        for (cylinder, strips) in cylinders {
            for &at in cylinder.rims.iter().flatten() {
                around.joined.entry(corner(at)).or_default();
            }
            for &strip in strips {
                *around.strips.entry(strip).or_default() += 1;
            }
        }
        for (index, face) in faces.iter().enumerate() {
            let mut sound = true;
            for points in std::iter::once(&face.outer).chain(&face.holes) {
                sound &= points.len() >= 3;
                let next = points.iter().cycle().skip(1);
                for (&a, &b) in points.iter().zip(next) {
                    let (a, b) = (corner(a), corner(b));
                    sound &= a != b;
                    let from = around.joined.get_mut(&a).map(|ends| ends.insert(b));
                    let to = around.joined.get_mut(&b).map(|ends| ends.insert(a));
                    if from.is_some() && to.is_some() {
                        around.sides.entry((a, b)).or_default().push(index);
                    }
                }
            }
            let plane = normal(&face.outer).zip(face.outer.first().copied());
            around.planes.push(plane.filter(|_| sound));
        }
        around
    }

    fn plane(&self, face: usize) -> Option<(Vector3, Point)> {
        self.planes.get(face).copied().flatten()
    }

    /// The faces that run from the first corner to the second.
    fn users(&self, (a, b): (Corner, Corner)) -> &[usize] {
        self.sides.get(&(a, b)).map_or(&[], Vec::as_slice)
    }
}

/// All that one cylinder changes.
struct Plan {
    strips: Vec<usize>,
    faces: Vec<(usize, RoundFace)>,
    /// Each arc, with the straight sides it stands for, in its own direction.
    arcs: Vec<(Arc, Vec<(Corner, Corner)>)>,
}

/// What `cylinder` changes, or nothing when it has to stay flat. `strips` are its faces in the
/// shell.
fn plan(
    cylinder: &Cylinder,
    strips: &[usize],
    faces: &[Face],
    around: &Around,
    closed: bool,
) -> Option<Plan> {
    let [low, high] = &cylinder.rims;
    let count = strips.len();
    let full = low.len() == count;
    let sound = high.len() == low.len() && ((full && count >= 3) || low.len() == count + 1);
    if count == 0 || !sound {
        return None;
    }
    // The corner after strip `i`: the last strip of a full cylinder ends where the first starts.
    let wrap = |i: usize| if i == low.len() { 0 } else { i };

    let color = faces.get(*strips.first()?)?.color;
    for (i, &strip) in strips.iter().enumerate() {
        let face = faces.get(strip)?;
        let j = wrap(i + 1);
        let (a, b) = (*low.get(j)?, *high.get(j)?);
        let mut wanted = [*low.get(i)?, a, b, *high.get(i)?];
        if !cylinder.outward {
            wanted.reverse();
        }
        let sound = around.strips.get(&strip) == Some(&1)
            && around.plane(strip).is_some()
            && face.holes.is_empty()
            && face.color == color
            && same_loop(&face.outer, &wanted);
        if !sound {
            return None;
        }
        // The line to the next strip goes away, so nothing else may use it.
        if full || i + 1 < count {
            let next = *strips.get(j)?;
            let (up, down) = if cylinder.outward {
                (strip, next)
            } else {
                (next, strip)
            };
            let (a, b) = (corner(a), corner(b));
            if around.users((a, b)) != [up] || around.users((b, a)) != [down] {
                return None;
            }
        }
    }

    let [x, y, z] = cylinder.axis;
    let axis = Vector3::new(x, y, z).unit()?;
    let [x, y, z] = cylinder.start;
    let start = Vector3::new(x, y, z);
    let start = (start - axis.scale(start.dot(axis))).unit()?;
    let round = |center: Point| Round {
        center,
        axis,
        start,
        radius: cylinder.radius,
    };
    let [base, top] = cylinder.centers.map(round);
    let surface =
        CylinderSurface::try_new(point(base.center), axis, start, cylinder.radius).ok()?;
    let ends = [
        (low, &base, base.angles(low, full)?, cylinder.outward),
        (high, &top, top.angles(high, full)?, !cylinder.outward),
    ];

    // Where one face ends and the next starts. A full cylinder is cut in two, so that no face
    // closes on itself.
    let mut cuts = vec![0];
    if full {
        let [(_, _, angles, _), _] = &ends;
        let half = angles.iter().enumerate().take(count).skip(1);
        let half = half.min_by(|a, b| (a.1 - PI).abs().total_cmp(&(b.1 - PI).abs()));
        cuts.push(half?.0);
    }
    cuts.push(count);

    let mut arcs = Vec::new();
    for (rim, round, angles, along) in &ends {
        let circle =
            CircleCurve::try_new(point(round.center), axis, start, cylinder.radius).ok()?;
        let arc = |from: usize, sides: Vec<(Corner, Corner)>| {
            let to = from + sides.len();
            let arc = Arc {
                circle,
                ends: [*rim.get(from)?, *rim.get(wrap(to))?],
                range: [*angles.get(from)?, *angles.get(to)?],
            };
            Some((arc, sides))
        };
        let (mut from, mut sides) = (0, Vec::new());
        let mut before: Option<Option<usize>> = None;
        for (i, &strip) in strips.iter().enumerate() {
            let (a, b) = (corner(*rim.get(i)?), corner(*rim.get(wrap(i + 1))?));
            // The strip runs along the arc on one rim, and against it on the other.
            let (own, other) = if *along {
                ((a, b), (b, a))
            } else {
                ((b, a), (a, b))
            };
            if around.users(own) != [strip] {
                return None;
            }
            let beside = match around.users(other) {
                [] if !closed => None,
                &[face] if !around.strips.contains_key(&face) => Some(face),
                _ => return None,
            };
            if before != Some(beside) {
                if let Some(face) = beside {
                    if !round.lies_in(around.plane(face)?) {
                        return None;
                    }
                }
            }
            // An arc goes on past a corner that only the two strips and one face beside them use.
            let edges = around.joined.get(&a).map_or(0, BTreeSet::len);
            if i > 0 && (cuts.contains(&i) || before != Some(beside) || edges != 3) {
                arcs.push(arc(from, std::mem::take(&mut sides))?);
                from = i;
            }
            sides.push((a, b));
            before = Some(beside);
        }
        arcs.push(arc(from, sides)?);
    }

    let mut round_faces = Vec::new();
    for pair in cuts.windows(2) {
        let &[from, to] = pair else { continue };
        let along = |rim: &[Point]| {
            let corners = (from..=to).map(|i| rim.get(wrap(i)).copied());
            corners.collect::<Option<Vec<Point>>>()
        };
        let mut outer = along(low)?;
        outer.extend(along(high)?.into_iter().rev());
        if !cylinder.outward {
            outer.reverse();
        }
        let face = RoundFace {
            surface,
            named_after: *strips.first()?,
            outward: cylinder.outward,
            outer,
        };
        round_faces.push((*strips.get(from)?, face));
    }
    Some(Plan {
        strips: strips.to_vec(),
        faces: round_faces,
        arcs,
    })
}

/// Whether a face has these four corners in this order, wherever it starts.
fn same_loop(outer: &[Point], wanted: &[Point; 4]) -> bool {
    let wanted = wanted.map(corner);
    let outer: Vec<Corner> = outer.iter().map(|&at| corner(at)).collect();
    let first = outer.iter().position(|at| Some(at) == wanted.first());
    outer.len() == wanted.len()
        && first.is_some_and(|first| {
            let around = outer.iter().cycle().skip(first).take(wanted.len());
            around.eq(&wanted)
        })
}

/// The circle at one end of a cylinder.
struct Round {
    center: Point,
    axis: Vector3,
    start: Vector3,
    radius: f64,
}

impl Round {
    /// The angle of each corner, growing along the rim, with a whole turn at the end of a full
    /// one. Nothing when a corner is off the circle or out of order.
    fn angles(&self, rim: &[Point], full: bool) -> Option<Vec<f64>> {
        let side = self.axis.cross(self.start);
        let mut angles: Vec<f64> = Vec::with_capacity(rim.len() + 1);
        for &at in rim {
            let from = minus(at, self.center);
            let angle = match angles.last() {
                None => 0.0,
                Some(&before) => {
                    let angle = from.dot(side).atan2(from.dot(self.start)).rem_euclid(TAU);
                    if angle.is_nan() || angle <= before || angle >= TAU {
                        return None;
                    }
                    angle
                }
            };
            let (sin, cos) = angle.sin_cos();
            let on = self.start.scale(self.radius * cos) + side.scale(self.radius * sin);
            let off = (from - on).norm();
            if off.is_nan() || off > OFF {
                return None;
            }
            angles.push(angle);
        }
        if full {
            angles.push(TAU);
        }
        Some(angles)
    }

    /// Whether the whole circle is in a plane.
    fn lies_in(&self, (normal, origin): (Vector3, Point)) -> bool {
        let away = minus(self.center, origin).dot(normal).abs();
        away + self.radius * normal.cross(self.axis).norm() <= OFF
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
