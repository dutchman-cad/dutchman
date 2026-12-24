//! What SolidCraft reads into a saved sketch that FreeCAD does not: ends it joins, and the
//! loops its "every profile" fills.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{json, Value};

/// How far apart (mm) two curve ends may be and still be one corner to SolidCraft.
const JOINED: f64 = 1e-4;
/// The most loops compared with each other.
const MAX_LOOPS: usize = 1000;
/// The most straight pieces all outlines of a sketch are compared as.
const MAX_PIECES: usize = 200_000;
/// Points taken along a whole circle or ellipse, or an arc.
const AROUND: u32 = 64;
/// Points taken along each span of a spline.
const PER_SPAN: u32 = 16;
/// The highest spline degree evaluated.
const MAX_DEGREE: usize = 25;

type Point = (f64, f64);

fn position(points: &[Value], index: &Value) -> Option<Point> {
    let pos = points
        .get(usize::try_from(index.as_u64()?).ok()?)?
        .get("pos")?;
    Some((pos.get(0)?.as_f64()?, pos.get(1)?.as_f64()?))
}

fn curves(sketch: &Value) -> impl Iterator<Item = &Value> {
    sketch
        .get("curves")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|curve| curve.get("construction").and_then(Value::as_bool) != Some(true))
}

/// The point indices where an open curve starts and ends.
fn ends(curve: &Value) -> Option<(&Value, &Value)> {
    match curve.get("type").and_then(Value::as_str)? {
        "line" | "arc" | "conic" => Some((curve.get("a")?, curve.get("b")?)),
        "spline" => {
            let poles = curve.get("pts")?.as_array()?;
            Some((poles.first()?, poles.last()?))
        }
        _ => None,
    }
}

/// Puts curve ends that SolidCraft joins at one place, midway between them as it does, so that
/// FreeCAD's wires close.
pub(crate) fn join_ends(sketch: &mut Value) {
    let indices: BTreeSet<usize> = curves(sketch)
        .filter_map(ends)
        .flat_map(|(a, b)| [a, b])
        .filter_map(|index| usize::try_from(index.as_u64()?).ok())
        .collect();
    let Some(points) = sketch.get_mut("points").and_then(Value::as_array_mut) else {
        return;
    };
    // Each corner's first point and members, by the cell of a grid as wide as the join.
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut corners: Vec<(Point, Vec<(usize, Point)>)> = Vec::new();
    for index in indices {
        let Some((x, y)) = points
            .get(index)
            .and_then(|point| point.get("pos"))
            .and_then(|pos| Some((pos.get(0)?.as_f64()?, pos.get(1)?.as_f64()?)))
        else {
            continue;
        };
        // Saturating casts: a coordinate too large for the grid only shares its edge cell.
        let (column, line) = ((x / JOINED).floor() as i64, (y / JOINED).floor() as i64);
        let near = (-1..=1)
            .flat_map(|i| (-1..=1).map(move |j| (i, j)))
            .filter_map(|(i, j)| grid.get(&(column.saturating_add(i), line.saturating_add(j))))
            .flatten()
            .copied()
            .find(|corner| {
                corners
                    .get(*corner)
                    .is_some_and(|((u, v), _)| (x - u).hypot(y - v) <= JOINED)
            });
        match near.and_then(|corner| corners.get_mut(corner)) {
            Some((_, members)) => members.push((index, (x, y))),
            None => {
                grid.entry((column, line)).or_default().push(corners.len());
                corners.push(((x, y), vec![(index, (x, y))]));
            }
        }
    }
    for (first, members) in corners {
        if members.iter().all(|(_, at)| *at == first) {
            continue;
        }
        let (sum, count) = members
            .iter()
            .fold(((0.0_f64, 0.0_f64), 0.0_f64), |((x, y), n), (_, (u, v))| {
                ((x + u, y + v), n + 1.0)
            });
        for (index, _) in members {
            if let Some(pos) = points.get_mut(index).and_then(|point| point.get_mut("pos")) {
                *pos = json!([sum.0 / count, sum.1 / count]);
            }
        }
    }
}

/// Leaves out a tangent between two curves that meet at a corner. The macro already joins their
/// ends there, and FreeCAD's solver calls a whole-curve tangent on top of that redundant, which
/// fails the feature. The curves are saved where they solved, so the shape does not change.
pub(crate) fn drop_joined_tangents(sketch: &mut Value) {
    let ends_of: Vec<Vec<u64>> = sketch
        .get("curves")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|curve| {
            ends(curve)
                .into_iter()
                .flat_map(|(a, b)| [a, b])
                .filter_map(Value::as_u64)
                .collect()
        })
        .collect();
    let meet = |constraint: &Value| {
        let curve = |key: &str| {
            let index = usize::try_from(constraint.get(key)?.as_u64()?).ok()?;
            ends_of.get(index)
        };
        matches!((curve("a"), curve("b")), (Some(a), Some(b)) if a.iter().any(|end| b.contains(end)))
    };
    if let Some(constraints) = sketch.get_mut("constraints").and_then(Value::as_array_mut) {
        constraints.retain(|constraint| {
            constraint.get("type").and_then(Value::as_str) != Some("tangent") || !meet(constraint)
        });
    }
}

/// A closed loop of a sketch, or a curve that closes none: its curves, and points along it in
/// order.
struct Shape {
    ids: Vec<String>,
    outline: Vec<Point>,
    closed: bool,
    /// The center and radius of a whole circle, which is compared exactly.
    circle: Option<(Point, f64)>,
    low: Point,
    high: Point,
}

impl Shape {
    fn new(
        ids: Vec<String>,
        outline: Vec<Point>,
        closed: bool,
        circle: Option<(Point, f64)>,
    ) -> Shape {
        let (mut low, mut high) = (
            (f64::INFINITY, f64::INFINITY),
            (f64::NEG_INFINITY, f64::NEG_INFINITY),
        );
        for &(x, y) in &outline {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        if let Some(((x, y), r)) = circle {
            (low, high) = ((x - r, y - r), (x + r, y + r));
        }
        Shape {
            ids,
            outline,
            closed,
            circle,
            low,
            high,
        }
    }

    /// The straight pieces of its outline.
    fn pieces(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let count = self.outline.len().saturating_sub(usize::from(!self.closed));
        self.outline
            .iter()
            .zip(self.outline.iter().cycle().skip(1))
            .take(count)
            .map(|(a, b)| (*a, *b))
    }

    /// Whether the boxes around two shapes meet.
    fn near(&self, other: &Shape) -> bool {
        self.low.0 <= other.high.0 + JOINED
            && other.low.0 <= self.high.0 + JOINED
            && self.low.1 <= other.high.1 + JOINED
            && other.low.1 <= self.high.1 + JOINED
    }

    /// Whether `point`, which is not on its boundary, lies inside this closed loop.
    fn holds(&self, point: Point) -> bool {
        match self.circle {
            Some(((x, y), r)) => (point.0 - x).hypot(point.1 - y) < r,
            None => encloses(&self.outline, point),
        }
    }
}

/// A curve between two corners.
struct Edge {
    id: String,
    from: (u64, u64),
    to: (u64, u64),
    samples: Vec<Point>,
}

/// Which loops to select so that FreeCAD, which fills a sketch by leaving every second loop as a
/// hole, fills what SolidCraft fills. `drawn_material` asks for SolidCraft's drawn material,
/// which keeps those holes; otherwise it is "every profile", which fills a loop inside another.
/// `None` when the whole sketch is right. Refuses when that cannot be told: curves that touch or
/// cross, and shared corners other than inside a convex frame of straight lines.
pub(crate) fn outermost(
    sketch: &Value,
    drawn_material: bool,
) -> Result<Option<Vec<Vec<String>>>, String> {
    let points = sketch
        .get("points")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut shapes = Vec::new();
    let mut edges = Vec::new();
    let mut pieces = 0_usize;
    let too_large = || "sketches with this many curve points are not supported yet".to_owned();
    for curve in curves(sketch) {
        let Some(id) = curve.get("id").and_then(Value::as_str) else {
            continue;
        };
        let kind = curve.get("type").and_then(Value::as_str);
        let at = |key: &str| curve.get(key).and_then(|index| position(points, index));
        if matches!(kind, Some("circle" | "ellipse")) {
            let radius = curve.get("r").and_then(Value::as_f64);
            let (Some((cx, cy)), Some(radius)) = (at("c"), radius) else {
                continue;
            };
            // The half axes: a circle's along x and y, an ellipse's toward its major point.
            let (u, v) = match at("m") {
                Some((mx, my)) if kind == Some("ellipse") => {
                    let (x, y) = (mx - cx, my - cy);
                    let scale = radius / x.hypot(y);
                    ((x, y), (-y * scale, x * scale))
                }
                _ => ((radius, 0.0), (0.0, radius)),
            };
            let outline = (0..AROUND)
                .map(|i| {
                    let turn = f64::from(i) / f64::from(AROUND) * std::f64::consts::TAU;
                    let (sin, cos) = turn.sin_cos();
                    (cx + u.0 * cos + v.0 * sin, cy + u.1 * cos + v.1 * sin)
                })
                .collect();
            let circle = (kind == Some("circle")).then_some(((cx, cy), radius));
            shapes.push(Shape::new(vec![id.to_owned()], outline, true, circle));
            pieces = pieces.saturating_add(AROUND as usize);
        } else {
            let Some((a, b)) = ends(curve) else {
                continue;
            };
            let (Some(a), Some(b)) = (position(points, a), position(points, b)) else {
                continue;
            };
            let mut samples = vec![a];
            if let (Some("arc"), Some((cx, cy))) = (kind, at("c")) {
                let start = (a.1 - cy).atan2(a.0 - cx);
                let mut end = (b.1 - cy).atan2(b.0 - cx);
                while end <= start {
                    end += std::f64::consts::TAU;
                }
                let radius = (a.0 - cx).hypot(a.1 - cy);
                samples.extend((1..AROUND).map(|i| {
                    let turn = start + (end - start) * f64::from(i) / f64::from(AROUND);
                    let (sin, cos) = turn.sin_cos();
                    (cx + radius * cos, cy + radius * sin)
                }));
            } else if kind == Some("conic") {
                let rho = curve
                    .get("rho")
                    .and_then(Value::as_f64)
                    .filter(|rho| *rho > 0.0 && *rho < 1.0);
                let (Some((x, y)), Some(rho)) = (at("apex"), rho) else {
                    return Err("conic curves of this kind are not supported yet".to_owned());
                };
                let weight = rho / (1.0 - rho);
                samples.extend((1..AROUND).map(|i| {
                    let t = f64::from(i) / f64::from(AROUND);
                    let (one, two, three) =
                        ((1.0 - t) * (1.0 - t), 2.0 * weight * t * (1.0 - t), t * t);
                    let sum = one + two + three;
                    (
                        (one * a.0 + two * x + three * b.0) / sum,
                        (one * a.1 + two * y + three * b.1) / sum,
                    )
                }));
            } else if let Some(poles) = curve.get("pts").and_then(Value::as_array) {
                let poles: Vec<Point> = poles
                    .iter()
                    .filter_map(|index| position(points, index))
                    .collect();
                let degree = curve
                    .get("degree")
                    .and_then(Value::as_u64)
                    .and_then(|degree| usize::try_from(degree).ok())
                    .filter(|degree| (1..=MAX_DEGREE).contains(degree) && *degree < poles.len())
                    .ok_or("splines of this kind are not supported yet")?;
                if poles.len() > MAX_PIECES / PER_SPAN as usize {
                    return Err(too_large());
                }
                samples.extend(spline(&poles, degree));
            }
            samples.push(b);
            pieces = pieces.saturating_add(samples.len());
            let corner = |p: Point| ((p.0 + 0.0).to_bits(), (p.1 + 0.0).to_bits());
            edges.push(Edge {
                id: id.to_owned(),
                from: corner(a),
                to: corner(b),
                samples,
            });
        }
        if pieces > MAX_PIECES {
            return Err(too_large());
        }
    }
    let unclear = || {
        "filling a sketch with shared, touching, or crossing curves is not supported yet".to_owned()
    };
    let round = shapes.len();
    if chain(&edges, &mut shapes) {
        // Only one thing is certain here: straight lines all lie within the convex hull of
        // their ends, so where its sides are drawn, every profile together is that hull.
        let (hull, only_chords) = frame(&edges).filter(|_| round == 0).ok_or_else(unclear)?;
        // Drawn material is the hull too only while nothing inside it bounds a hole.
        return if drawn_material && !only_chords {
            Err(unclear())
        } else {
            Ok(Some(vec![hull]))
        };
    }
    let loops = shapes.iter().filter(|shape| shape.closed).count();
    if loops > MAX_LOOPS {
        return Err("profiles of more than 1000 loops are not supported yet".to_owned());
    }
    if meet(&shapes) {
        return Err(unclear());
    }
    if drawn_material {
        return Ok(None);
    }
    // No two outlines meet, so one point of a loop tells on which side of another all of it is.
    let outer: Vec<Vec<String>> = shapes
        .iter()
        .enumerate()
        .filter(|(_, shape)| shape.closed)
        .filter(|(i, one)| {
            let Some(&point) = one.outline.first() else {
                return true;
            };
            !shapes.iter().enumerate().any(|(j, other)| {
                *i != j
                    && other.closed
                    && one.low.0 >= other.low.0
                    && one.low.1 >= other.low.1
                    && one.high.0 <= other.high.0
                    && one.high.1 <= other.high.1
                    && other.holds(point)
            })
        })
        .map(|(_, shape)| shape.ids.clone())
        .collect();
    Ok((outer.len() < loops).then_some(outer))
}

/// The points inside a spline, between its first and last pole, with the clamped uniform knots
/// the macro builds it with.
fn spline(poles: &[Point], degree: usize) -> Vec<Point> {
    let spans = poles.len().saturating_sub(degree);
    let last = u32::try_from(spans).map_or(0.0, f64::from);
    let knot = |index: usize| {
        u32::try_from(index.saturating_sub(degree)).map_or(last, |n| f64::from(n).min(last))
    };
    let samples = u32::try_from(spans).map_or(0, |spans| spans.saturating_mul(PER_SPAN));
    (1..samples)
        .filter_map(|i| {
            let t = f64::from(i) / f64::from(PER_SPAN);
            let span = (i / PER_SPAN) as usize + degree;
            // De Boor's algorithm on the poles that shape this span.
            let mut at = poles.get(span.checked_sub(degree)?..=span)?.to_vec();
            for r in 1..=degree {
                for j in (r..=degree).rev() {
                    let low = knot(j + span - degree);
                    let weight = (t - low) / (knot(j + 1 + span - r) - low);
                    let before = *at.get(j - 1)?;
                    let here = at.get_mut(j)?;
                    *here = (
                        before.0 + (here.0 - before.0) * weight,
                        before.1 + (here.1 - before.1) * weight,
                    );
                }
            }
            at.last().copied()
        })
        .collect()
}

/// Adds the closed chains of `edges` to `shapes`, and each curve that closes none by itself.
/// Returns whether any corner joins more than two curves, and then adds nothing.
fn chain(edges: &[Edge], shapes: &mut Vec<Shape>) -> bool {
    let mut corners: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for (index, edge) in edges.iter().enumerate() {
        corners.entry(edge.from).or_default().push(index);
        corners.entry(edge.to).or_default().push(index);
    }
    if corners.values().any(|at| at.len() > 2) {
        return true;
    }
    let mut taken = vec![false; edges.len()];
    let mut looped = vec![false; edges.len()];
    for (first, start) in edges.iter().enumerate() {
        let mut ids = Vec::new();
        let mut members = Vec::new();
        let mut outline = Vec::new();
        let (mut index, mut entry) = (first, start.from);
        let closed = loop {
            let (Some(edge), Some(seen)) = (edges.get(index), taken.get_mut(index)) else {
                break false;
            };
            if std::mem::replace(seen, true) {
                break index == first && !ids.is_empty() && entry == start.from;
            }
            ids.push(edge.id.clone());
            members.push(index);
            let exit = if entry == edge.from {
                outline.extend(edge.samples.iter().copied());
                edge.to
            } else {
                outline.extend(edge.samples.iter().rev().copied());
                edge.from
            };
            let next = corners
                .get(&exit)
                .and_then(|at| at.iter().find(|other| **other != index).or(at.first()));
            let Some(&next) = next else {
                break false;
            };
            // An open chain has a corner with this curve alone.
            if corners.get(&exit).is_some_and(|at| at.len() < 2) {
                break false;
            }
            (index, entry) = (next, exit);
        };
        if closed {
            for member in members {
                if let Some(looped) = looped.get_mut(member) {
                    *looped = true;
                }
            }
            shapes.push(Shape::new(ids, outline, true, None));
        }
    }
    for (edge, looped) in edges.iter().zip(looped) {
        if !looped {
            shapes.push(Shape::new(
                vec![edge.id.clone()],
                edge.samples.clone(),
                false,
                None,
            ));
        }
    }
    false
}

/// The sides of the convex hull of the ends of `edges`, when every edge is a straight line and
/// every side of the hull is drawn, and whether every other line runs between its corners.
fn frame(edges: &[Edge]) -> Option<(Vec<String>, bool)> {
    if edges.iter().any(|edge| edge.samples.len() != 2) {
        return None;
    }
    let place = |(x, y): (u64, u64)| (f64::from_bits(x), f64::from_bits(y));
    let mut ends: Vec<(u64, u64)> = edges.iter().flat_map(|e| [e.from, e.to]).collect();
    ends.sort_by(|a, b| {
        let (a, b) = (place(*a), place(*b));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    ends.dedup();
    // Andrew's monotone chain: the lower side, then the upper.
    let half = |ends: &mut dyn Iterator<Item = &(u64, u64)>| {
        let mut side: Vec<(u64, u64)> = Vec::new();
        for &end in ends {
            while let [.., a, b] = side.as_slice() {
                if turn(place(*a), place(*b), place(end)) > 0.0 {
                    break;
                }
                side.pop();
            }
            side.push(end);
        }
        side.pop();
        side
    };
    let mut hull = half(&mut ends.iter());
    hull.extend(half(&mut ends.iter().rev()));
    if hull.len() < 3 {
        return None;
    }
    let mut lines = HashMap::new();
    for edge in edges {
        lines.insert((edge.from, edge.to), edge.id.as_str());
        lines.insert((edge.to, edge.from), edge.id.as_str());
    }
    let sides = hull
        .iter()
        .zip(hull.iter().cycle().skip(1))
        .map(|(a, b)| lines.get(&(*a, *b)).map(|id| (*id).to_owned()))
        .collect::<Option<Vec<_>>>()?;
    let corners: HashSet<&(u64, u64)> = hull.iter().collect();
    let only_chords = edges
        .iter()
        .all(|edge| corners.contains(&edge.from) && corners.contains(&edge.to));
    Some((sides, only_chords))
}

/// Twice the signed area of the triangle: positive where `c` is left of `a` to `b`.
fn turn(a: Point, b: Point, c: Point) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// The distance from `p` to the piece from `a` to `b`.
fn distance(p: Point, (a, b): (Point, Point)) -> f64 {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let length = x * x + y * y;
    let along = if length > 0.0 {
        (((p.0 - a.0) * x + (p.1 - a.1) * y) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - x * along).hypot(p.1 - a.1 - y * along)
}

/// Whether two pieces pass through each other.
fn through(one: (Point, Point), other: (Point, Point)) -> bool {
    let apart = |(a, b): (Point, Point), (c, d): (Point, Point)| {
        let (c, d) = (turn(a, b, c), turn(a, b, d));
        (c > 0.0 && d < 0.0) || (c < 0.0 && d > 0.0)
    };
    apart(one, other) && apart(other, one)
}

/// Whether any two outlines touch or cross, or one passes through itself. Curves that close
/// nothing may share their ends.
fn meet(shapes: &[Shape]) -> bool {
    // Circles against everything near them, exactly.
    for (i, one) in shapes.iter().enumerate() {
        let Some((center, radius)) = one.circle else {
            continue;
        };
        for (j, other) in shapes.iter().enumerate() {
            // Two circles are compared once.
            if i == j || (other.circle.is_some() && j < i) || !one.near(other) {
                continue;
            }
            let found = match other.circle {
                Some((at, size)) => {
                    let apart = (at.0 - center.0).hypot(at.1 - center.1);
                    apart <= radius + size + JOINED && apart >= (radius - size).abs() - JOINED
                }
                None => other.pieces().any(|piece| {
                    let far = |p: Point| (p.0 - center.0).hypot(p.1 - center.1);
                    distance(center, piece) <= radius + JOINED
                        && far(piece.0).max(far(piece.1)) >= radius - JOINED
                }),
            };
            if found {
                return true;
            }
        }
    }
    // The rest piece by piece, taken from left to right so that only neighbors are compared.
    let mut pieces: Vec<(f64, f64, (Point, Point), usize)> = shapes
        .iter()
        .enumerate()
        .filter(|(_, shape)| shape.circle.is_none())
        .flat_map(|(owner, shape)| {
            shape
                .pieces()
                .map(move |(a, b)| (a.0.min(b.0), a.0.max(b.0), (a, b), owner))
        })
        .collect();
    pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
    let open = |owner: usize| shapes.get(owner).is_some_and(|shape| !shape.closed);
    for (index, &(_, right, one, owner)) in pieces.iter().enumerate() {
        let (a, b) = one;
        for &(left, _, other, whose) in pieces.iter().skip(index + 1) {
            if left > right + JOINED {
                break;
            }
            let (c, d) = other;
            if c.1.min(d.1) > a.1.max(b.1) + JOINED || a.1.min(b.1) > c.1.max(d.1) + JOINED {
                continue;
            }
            if through(one, other) {
                return true;
            }
            let joined = open(owner) && open(whose) && (a == c || a == d || b == c || b == d);
            if owner != whose
                && !joined
                && (distance(a, other) <= JOINED
                    || distance(b, other) <= JOINED
                    || distance(c, one) <= JOINED
                    || distance(d, one) <= JOINED)
            {
                return true;
            }
        }
    }
    false
}

/// Whether `point` lies inside the polygon `outline`.
fn encloses(outline: &[Point], (x, y): Point) -> bool {
    let mut inside = false;
    for (&(ax, ay), &(bx, by)) in outline.iter().zip(outline.iter().cycle().skip(1)) {
        if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
            inside = !inside;
        }
    }
    inside
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A 10 mm square whose last side ends `gap` millimeters short of the first corner, with a
    /// circle inside.
    fn framed(gap: f64) -> Value {
        json!({"points": [{"pos": [0, 0]}, {"pos": [10, 0]}, {"pos": [10, 10]},
                {"pos": [0, 10]}, {"pos": [0, gap]}, {"pos": [5, 5]}],
            "curves": [{"id": "l1", "type": "line", "a": 0, "b": 1},
                {"id": "l2", "type": "line", "a": 1, "b": 2},
                {"id": "l3", "type": "line", "a": 2, "b": 3},
                {"id": "l4", "type": "line", "a": 3, "b": 4},
                {"id": "c1", "type": "circle", "c": 5, "r": 2}]})
    }

    #[test]
    fn ends_within_the_join_meet_and_wider_gaps_stay() {
        let mut sketch = framed(5e-5);
        join_ends(&mut sketch);
        assert_eq!(sketch["points"][4]["pos"], json!([0.0, 2.5e-5]));
        assert_eq!(sketch["points"][0]["pos"], json!([0.0, 2.5e-5]));
        let mut sketch = framed(2e-4);
        join_ends(&mut sketch);
        assert_eq!(sketch["points"][4]["pos"], json!([0, 2e-4]));
    }

    #[test]
    fn only_the_outer_loop_of_nested_loops_is_taken() {
        let mut sketch = framed(5e-5);
        join_ends(&mut sketch);
        assert_eq!(
            outermost(&sketch, false).unwrap(),
            Some(vec![vec![
                "l1".to_owned(),
                "l2".to_owned(),
                "l3".to_owned(),
                "l4".to_owned()
            ]])
        );
        // Beside the square instead of inside it.
        sketch["points"][5]["pos"] = json!([20, 5]);
        assert_eq!(outermost(&sketch, false).unwrap(), None);
        // Across its side.
        sketch["points"][5]["pos"] = json!([10, 5]);
        assert!(outermost(&sketch, false).is_err());
    }

    #[test]
    fn a_loop_beside_shared_curves_is_refused() {
        let mut sketch = framed(0.0);
        sketch["curves"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "d", "type": "line", "a": 0, "b": 2}));
        join_ends(&mut sketch);
        assert!(outermost(&sketch, false).is_err());
        // Without the circle it is a frame with a diagonal, filled whole either way.
        sketch["curves"].as_array_mut().unwrap().remove(4);
        let frame = outermost(&sketch, false).unwrap().unwrap();
        assert_eq!(sides(&frame), ["l1", "l2", "l3", "l4"]);
        assert_eq!(outermost(&sketch, true).unwrap().unwrap(), frame);
    }

    /// The ids of a single selected loop, in order.
    fn sides(loops: &[Vec<String>]) -> Vec<&str> {
        assert_eq!(loops.len(), 1);
        let mut ids: Vec<&str> = loops[0].iter().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    /// A sketch of closed polygons, the lines of the first named `a0`, `a1`, and so on.
    fn polygons(outlines: &[&[[f64; 2]]]) -> Value {
        let mut points = Vec::new();
        let mut curves = Vec::new();
        for (name, outline) in ('a'..).zip(outlines) {
            let first = points.len();
            for (i, at) in outline.iter().enumerate() {
                points.push(json!({"pos": at}));
                curves.push(json!({"id": format!("{name}{i}"), "type": "line",
                    "a": first + i, "b": first + (i + 1) % outline.len()}));
            }
        }
        json!({"points": points, "curves": curves})
    }

    const SQUARE: &[[f64; 2]] = &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];

    #[test]
    fn a_loop_across_a_concave_outline_is_refused() {
        let u: &[[f64; 2]] = &[
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [7.0, 10.0],
            [7.0, 3.0],
            [3.0, 3.0],
            [3.0, 10.0],
            [0.0, 10.0],
        ];
        // Every corner of the rectangle is in an arm, and two of its sides cross the notch.
        let across: &[[f64; 2]] = &[[1.0, 5.0], [9.0, 5.0], [9.0, 7.0], [1.0, 7.0]];
        for drawn in [false, true] {
            assert!(outermost(&polygons(&[u, across]), drawn).is_err());
        }
        // A circle that reaches into the notch is caught however little it does.
        for (radius, meets) in [(0.999, false), (1.001, true)] {
            let mut sketch = polygons(&[u]);
            sketch["points"]
                .as_array_mut()
                .unwrap()
                .push(json!({"pos": [2, 6]}));
            sketch["curves"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": "c", "type": "circle", "c": 8, "r": radius}));
            assert_eq!(outermost(&sketch, false).is_err(), meets, "{radius}");
        }
    }

    #[test]
    fn a_frame_with_diagonals_and_an_inner_square_is_filled_or_refused() {
        let inner: &[[f64; 2]] = &[[3.0, 3.0], [7.0, 3.0], [7.0, 7.0], [3.0, 7.0]];
        let mut sketch = polygons(&[SQUARE, inner]);
        for (id, a, b) in [("d", 0, 2), ("e", 1, 3)] {
            sketch["curves"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": id, "type": "line", "a": a, "b": b}));
        }
        let filled = outermost(&sketch, false).unwrap().unwrap();
        assert_eq!(sides(&filled), ["a0", "a1", "a2", "a3"]);
        assert!(outermost(&sketch, true).is_err());
        // With a side missing there is no frame to be sure of.
        sketch["curves"].as_array_mut().unwrap().remove(0);
        assert!(outermost(&sketch, false).is_err());
    }

    #[test]
    fn outlines_that_cross_or_touch_are_refused_for_drawn_material_too() {
        let over: &[[f64; 2]] = &[[5.0, 5.0], [15.0, 5.0], [15.0, 15.0], [5.0, 15.0]];
        let against: &[[f64; 2]] = &[[10.0, 2.0], [15.0, 2.0], [15.0, 8.0], [10.0, 8.0]];
        let bowtie: &[[f64; 2]] = &[[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]];
        for sketch in [
            polygons(&[SQUARE, over]),
            polygons(&[SQUARE, against]),
            polygons(&[bowtie]),
        ] {
            for drawn in [false, true] {
                assert!(outermost(&sketch, drawn).is_err(), "{sketch}");
            }
        }
    }

    #[test]
    fn three_levels_keep_only_the_outermost() {
        let middle: &[[f64; 2]] = &[[2.0, 2.0], [8.0, 2.0], [8.0, 8.0], [2.0, 8.0]];
        let inner: &[[f64; 2]] = &[[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]];
        let sketch = polygons(&[inner, SQUARE, middle]);
        let filled = outermost(&sketch, false).unwrap().unwrap();
        assert_eq!(sides(&filled), ["b0", "b1", "b2", "b3"]);
        assert_eq!(outermost(&sketch, true).unwrap(), None);
    }

    #[test]
    fn a_conic_closes_a_loop_with_a_line() {
        // A parabola over its chord holds a circle that the chord alone does not.
        let sketch = json!({
            "points": [{"pos": [-10.0, 0.0]}, {"pos": [10.0, 0.0]}, {"pos": [0.0, 24.0]},
                {"pos": [0.0, 6.0]}],
            "curves": [{"id": "l", "type": "line", "a": 0, "b": 1},
                {"id": "n", "type": "conic", "a": 0, "b": 1, "apex": 2, "rho": 0.5},
                {"id": "c", "type": "circle", "c": 3, "r": 2.0}]});
        let outer = outermost(&sketch, false).unwrap().unwrap();
        assert_eq!(outer.len(), 1);
        assert!(!outer[0].contains(&"c".to_owned()), "{outer:?}");
    }

    #[test]
    fn arcs_ellipses_and_splines_are_followed() {
        // A half disk of radius 5 above the x axis, and a small circle at `at`.
        let half = |at: [f64; 2]| {
            json!({"points": [{"pos": [5, 0]}, {"pos": [-5, 0]}, {"pos": [0, 0]}, {"pos": at}],
                "curves": [{"id": "a", "type": "arc", "a": 0, "b": 1, "c": 2},
                    {"id": "l", "type": "line", "a": 1, "b": 0},
                    {"id": "c", "type": "circle", "c": 3, "r": 0.5}]})
        };
        // An ellipse 10 by 3, and the same small circle.
        let oval = |at: [f64; 2]| {
            json!({"points": [{"pos": [0, 0]}, {"pos": [10, 0]}, {"pos": at}],
                "curves": [{"id": "e", "type": "ellipse", "c": 0, "m": 1, "r": 3},
                    {"id": "c", "type": "circle", "c": 2, "r": 0.5}]})
        };
        // A spline closed by a line: it rises to 7.5, well under its poles at 10.
        let hump = |at: [f64; 2]| {
            json!({"points": [{"pos": [0, 0]}, {"pos": [0, 10]}, {"pos": [10, 10]},
                    {"pos": [10, 0]}, {"pos": at}],
                "curves": [{"id": "s", "type": "spline", "pts": [0, 1, 2, 3], "degree": 3},
                    {"id": "l", "type": "line", "a": 3, "b": 0},
                    {"id": "c", "type": "circle", "c": 4, "r": 0.5}]})
        };
        for (sketch, inside) in [
            (half([0.0, 3.0]), true),
            (half([0.0, -3.0]), false),
            (oval([8.0, 0.0]), true),
            (oval([0.0, 5.0]), false),
            (hump([5.0, 6.0]), true),
            (hump([5.0, 8.5]), false),
        ] {
            let filled = outermost(&sketch, false).unwrap();
            assert_eq!(filled.is_some(), inside, "{sketch}");
        }
        for sketch in [half([0.0, 5.0]), oval([10.0, 0.0]), hump([5.0, 7.5])] {
            assert!(outermost(&sketch, false).is_err(), "{sketch}");
        }
    }

    /// The most loops taken, all inside each other, as circles and as ellipses.
    #[test]
    fn a_thousand_nested_loops_are_compared() {
        for kind in ["circle", "ellipse"] {
            let curves: Vec<Value> = (1..=MAX_LOOPS)
                .map(|i| json!({"id": format!("c{i}"), "type": kind, "c": 0, "r": i}))
                .collect();
            let sketch = json!({"points": [{"pos": [0, 0]}], "curves": curves});
            let filled = outermost(&sketch, false);
            // An ellipse without a major point is round, and compared piece by piece.
            assert_eq!(filled.unwrap().unwrap(), [vec![format!("c{MAX_LOOPS}")]]);
        }
    }

    #[test]
    fn only_tangents_between_curves_that_meet_are_left_out() {
        let mut sketch = json!({"curves": [
                {"id": "l1", "type": "line", "a": 0, "b": 1},
                {"id": "a1", "type": "arc", "a": 1, "b": 2, "c": 3},
                {"id": "c1", "type": "circle", "c": 4, "r": 1}],
            "constraints": [{"type": "tangent", "a": 0, "b": 1},
                {"type": "tangent", "a": 0, "b": 2}, {"type": "equal", "a": 0, "b": 1}]});
        drop_joined_tangents(&mut sketch);
        assert_eq!(
            sketch["constraints"],
            json!([{"type": "tangent", "a": 0, "b": 2}, {"type": "equal", "a": 0, "b": 1}])
        );
    }
}
