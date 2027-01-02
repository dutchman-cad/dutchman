//! Holds for the freedom a source sketch leaves.
//!
//! A source sketch is often not fully dimensioned: a chamfer end that slides along its edge, a
//! corner nothing pins. The source application leaves such a point where it was drawn when a
//! dimension is edited, because it only moves what the constraints force. SolidCraft's solver
//! settles the same freedom wherever the edit lands it, so one edit of a parameter can fling a
//! loose point far from the profile. When a sketch has a parameter-driven dimension, each
//! remaining freedom (of a sketch only a few short of determined) is held at its drawn position by a dimension from the sketch origin that
//! has no parameter, so an edit moves what the dimensions move and nothing else.

// The matrices are built here with one row per equation and one column per unknown, so every
// index below is in range by construction.
#![allow(clippy::indexing_slicing)]

use serde_json::{json, Value};

/// Step of the numerical derivative, in sketch units.
const STEP: f64 = 1e-6;
/// A pivot smaller than this is no pivot: that direction is free.
const PIVOT: f64 = 1e-7;
/// A sketch left with more freedom than this was drawn loose on purpose, not left a dimension
/// short, and keeps it.
const MAX_HELD: usize = 4;
/// Sketches above this many unknowns are left alone (the elimination is cubic).
const MAX_UNKNOWNS: usize = 240;

/// One curve, as the residuals read it.
#[derive(Clone, Copy)]
enum Shape {
    Line(usize, usize),
    /// Center point, radius unknown.
    Circle(usize, usize),
    /// Center, start, end points.
    Arc(usize, usize, usize),
}

struct Sketch {
    shapes: Vec<Option<Shape>>,
    /// The unknowns: two per point, then one per circle radius.
    start: Vec<f64>,
    fixed: Vec<bool>,
}

fn index(value: &Value, key: &str) -> Option<usize> {
    usize::try_from(value.get(key)?.as_u64()?).ok()
}

impl Sketch {
    /// The sketch, unless it has more unknowns than the elimination takes. `skip` leaves a curve
    /// this analysis does not model without a shape, so that only the constraints that name it go
    /// unmodeled; otherwise the whole sketch is not read.
    fn read(points: &[Value], curves: &[Value], skip: bool) -> Option<Sketch> {
        Self::read_any(points, curves, skip).filter(|sketch| sketch.start.len() <= MAX_UNKNOWNS)
    }

    /// [`Sketch::read`] for a sketch of any size.
    fn read_any(points: &[Value], curves: &[Value], skip: bool) -> Option<Sketch> {
        let mut start = Vec::new();
        let mut fixed = Vec::new();
        for point in points {
            let pos = point.get("pos")?.as_array()?;
            start.push(pos.first()?.as_f64()?);
            start.push(pos.get(1)?.as_f64()?);
            let held = point.get("fixed").and_then(Value::as_bool) == Some(true);
            fixed.extend([held, held]);
        }
        let mut shapes = Vec::new();
        for curve in curves {
            let held = curve.get("fixed").and_then(Value::as_bool) == Some(true);
            let shape = match curve.get("type")?.as_str()? {
                "line" => Shape::Line(index(curve, "a")?, index(curve, "b")?),
                "circle" => {
                    let radius = curve.get("r")?.as_f64()?;
                    start.push(radius);
                    fixed.push(held);
                    Shape::Circle(index(curve, "c")?, start.len() - 1)
                }
                "arc" => Shape::Arc(index(curve, "c")?, index(curve, "a")?, index(curve, "b")?),
                _ if skip => {
                    shapes.push(None);
                    continue;
                }
                _ => return None,
            };
            if held {
                match shape {
                    Shape::Line(a, b) => {
                        for p in [a, b] {
                            fixed[2 * p] = true;
                            fixed[2 * p + 1] = true;
                        }
                    }
                    Shape::Circle(c, _) => {
                        fixed[2 * c] = true;
                        fixed[2 * c + 1] = true;
                    }
                    Shape::Arc(c, a, b) => {
                        for p in [c, a, b] {
                            fixed[2 * p] = true;
                            fixed[2 * p + 1] = true;
                        }
                    }
                }
            }
            shapes.push(Some(shape));
        }
        Some(Sketch {
            shapes,
            start,
            fixed,
        })
    }

    fn shape(&self, curve: usize) -> Option<Shape> {
        *self.shapes.get(curve)?
    }
}

fn point(v: &[f64], p: usize) -> [f64; 2] {
    [v[2 * p], v[2 * p + 1]]
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn norm(a: [f64; 2]) -> f64 {
    a[0].hypot(a[1])
}

/// The radius a circle or arc has at `v`.
fn radius(shape: Shape, v: &[f64]) -> Option<f64> {
    match shape {
        Shape::Circle(_, r) => v.get(r).copied(),
        Shape::Arc(c, a, _) => Some(norm(sub(point(v, a), point(v, c)))),
        Shape::Line(..) => None,
    }
}

fn centre(shape: Shape) -> Option<usize> {
    match shape {
        Shape::Circle(c, _) | Shape::Arc(c, _, _) => Some(c),
        Shape::Line(..) => None,
    }
}

/// An angle wrapped into [-π, π).
fn wrapped(angle: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    (angle + PI).rem_euclid(TAU) - PI
}

/// The residuals of one constraint at `v`; `None` for a kind this analysis does not model.
fn residuals(sketch: &Sketch, constraint: &Value, v: &[f64]) -> Option<Vec<f64>> {
    let kind = constraint.get("type")?.as_str()?;
    let p = || index(constraint, "p");
    let q = || index(constraint, "q");
    let a = || sketch.shape(index(constraint, "a")?);
    let b = || sketch.shape(index(constraint, "b")?);
    let line = |s: Shape| match s {
        Shape::Line(x, y) => Some(sub(point(v, y), point(v, x))),
        _ => None,
    };
    Some(match kind {
        "coincident" => {
            let d = sub(point(v, p()?), point(v, q()?));
            vec![d[0], d[1]]
        }
        "fix" => {
            let at = point(v, p()?);
            let was = point(&sketch.start, p()?);
            vec![at[0] - was[0], at[1] - was[1]]
        }
        "horizontal" | "vertical" => {
            let Shape::Line(x, y) = sketch.shape(index(constraint, "l")?)? else {
                return None;
            };
            let d = sub(point(v, y), point(v, x));
            vec![if kind == "horizontal" { d[1] } else { d[0] }]
        }
        "parallel" => vec![cross(line(a()?)?, line(b()?)?)],
        "perpendicular" => vec![dot(line(a()?)?, line(b()?)?)],
        "collinear" => {
            let (Shape::Line(x, _), Shape::Line(..)) = (a()?, b()?) else {
                return None;
            };
            let d = line(a()?)?;
            let Shape::Line(u, w) = b()? else {
                return None;
            };
            vec![
                cross(d, sub(point(v, u), point(v, x))),
                cross(d, sub(point(v, w), point(v, x))),
            ]
        }
        "distance_x" => vec![point(v, q()?)[0] - point(v, p()?)[0]],
        "distance_y" => vec![point(v, q()?)[1] - point(v, p()?)[1]],
        "distance" => vec![norm(sub(point(v, q()?), point(v, p()?)))],
        "length" => vec![norm(line(sketch.shape(index(constraint, "l")?)?)?)],
        "point_line_distance" => {
            let Shape::Line(x, y) = sketch.shape(index(constraint, "l")?)? else {
                return None;
            };
            let d = sub(point(v, y), point(v, x));
            vec![cross(d, sub(point(v, p()?), point(v, x))) / norm(d).max(1e-12)]
        }
        "pattern_radius" => vec![radius(a()?, v)? - radius(b()?, v)?],
        "pattern_point" => {
            let pair = |value: &Value| Some([value.get(0)?.as_f64()?, value.get(1)?.as_f64()?]);
            let center = match index(constraint, "center") {
                Some(c) => point(v, c),
                None => [0.0, 0.0],
            };
            let mut offset = pair(constraint.get("offset")?)?;
            for along in constraint.get("directions")?.as_array()? {
                if along.is_null() {
                    continue;
                }
                let l = usize::try_from(along.get(0)?.as_u64()?).ok()?;
                let d = line(sketch.shape(l)?)?;
                let [u, w] = pair(along.get(1)?)?;
                let length = norm(d).max(1e-12);
                offset[0] += (d[0] * u - d[1] * w) / length;
                offset[1] += (d[1] * u + d[0] * w) / length;
            }
            let (sin, cos) = constraint.get("angle")?.as_f64()?.sin_cos();
            let from = sub(point(v, p()?), center);
            let to = sub(point(v, q()?), center);
            vec![
                to[0] - (from[0] * cos - from[1] * sin) - offset[0],
                to[1] - (from[0] * sin + from[1] * cos) - offset[1],
            ]
        }
        "symmetric" => {
            let Shape::Line(x, y) = sketch.shape(index(constraint, "l")?)? else {
                return None;
            };
            let d = sub(point(v, y), point(v, x));
            let (first, second) = (point(v, p()?), point(v, q()?));
            let middle = [(first[0] + second[0]) / 2.0, (first[1] + second[1]) / 2.0];
            let length = norm(d).max(1e-12);
            vec![
                cross(d, sub(middle, point(v, x))) / length,
                dot(d, sub(second, first)) / length,
            ]
        }
        "point_circle_distance" => {
            let shape = sketch.shape(index(constraint, "c")?)?;
            vec![norm(sub(point(v, p()?), point(v, centre(shape)?))) - radius(shape, v)?]
        }
        "circle_circle_distance" => {
            let (x, y) = (a()?, b()?);
            let between = norm(sub(point(v, centre(x)?), point(v, centre(y)?)));
            let (rx, ry) = (radius(x, v)?, radius(y, v)?);
            vec![match constraint.get("circles").and_then(Value::as_str) {
                Some("nested") => {
                    let start = radius(x, &sketch.start)? - radius(y, &sketch.start)?;
                    (rx - ry) * start.signum() - between
                }
                _ => between - rx - ry,
            }]
        }
        "point_on_curve" => {
            let shape = sketch.shape(index(constraint, "c")?)?;
            let at = point(v, p()?);
            match shape {
                Shape::Line(x, y) => {
                    let d = sub(point(v, y), point(v, x));
                    vec![cross(d, sub(at, point(v, x))) / norm(d).max(1e-12)]
                }
                _ => vec![norm(sub(at, point(v, centre(shape)?))) - radius(shape, v)?],
            }
        }
        "concentric" => {
            let d = sub(point(v, centre(a()?)?), point(v, centre(b()?)?));
            vec![d[0], d[1]]
        }
        "midpoint" => {
            let Shape::Line(x, y) = sketch.shape(index(constraint, "l")?)? else {
                return None;
            };
            let m = point(v, p()?);
            let (s, e) = (point(v, x), point(v, y));
            vec![m[0] - (s[0] + e[0]) / 2.0, m[1] - (s[1] + e[1]) / 2.0]
        }
        "diameter" | "radius" => {
            vec![radius(sketch.shape(index(constraint, "c")?)?, v)?]
        }
        "equal" => match (a()?, b()?) {
            (Shape::Line(..), Shape::Line(..)) => {
                vec![norm(line(a()?)?) - norm(line(b()?)?)]
            }
            (x, y) => vec![radius(x, v)? - radius(y, v)?],
        },
        // Angles count from the drawn one, so that none of them jumps by a full turn.
        "angle" | "line_angle" => {
            let turn = |v: &[f64]| {
                let along = |s: Shape| match s {
                    Shape::Line(x, y) => Some(sub(point(v, y), point(v, x))),
                    _ => None,
                };
                Some(if kind == "line_angle" {
                    let d = along(sketch.shape(index(constraint, "l")?)?)?;
                    d[1].atan2(d[0])
                } else {
                    let (x, y) = (along(a()?)?, along(b()?)?);
                    cross(x, y).atan2(dot(x, y))
                })
            };
            vec![wrapped(turn(v)? - turn(&sketch.start)?)]
        }
        "arc_sweep" => {
            let Shape::Arc(c, s, e) = sketch.shape(index(constraint, "c")?)? else {
                return None;
            };
            let sweep = |v: &[f64]| {
                let (x, y) = (sub(point(v, s), point(v, c)), sub(point(v, e), point(v, c)));
                cross(x, y).atan2(dot(x, y))
            };
            vec![wrapped(sweep(v) - sweep(&sketch.start))]
        }
        "tangent" => {
            let (x, y) = (a()?, b()?);
            match (x, y) {
                (Shape::Line(s, e), round) | (round, Shape::Line(s, e)) => {
                    let d = sub(point(v, e), point(v, s));
                    let c = point(v, centre(round)?);
                    let mut out = vec![
                        cross(d, sub(c, point(v, s))).abs() / norm(d).max(1e-12)
                            - radius(round, v)?,
                    ];
                    // Where the line and the arc share an end, that end is the touching
                    // point: the line is square to the radius there.
                    if let Shape::Arc(_, a, b) = round {
                        for end in [a, b] {
                            if end == s || end == e {
                                out.push(dot(d, sub(point(v, end), c)));
                            }
                        }
                    }
                    out
                }
                _ => {
                    let gap = norm(sub(point(v, centre(x)?), point(v, centre(y)?)));
                    let (rx, ry) = (radius(x, v)?, radius(y, v)?);
                    let (rx0, ry0) = (radius(x, &sketch.start)?, radius(y, &sketch.start)?);
                    let gap0 = norm(sub(
                        point(&sketch.start, centre(x)?),
                        point(&sketch.start, centre(y)?),
                    ));
                    let outer = (gap0 - (rx0 + ry0)).abs() <= (gap0 - (rx0 - ry0).abs()).abs();
                    vec![if outer {
                        gap - (rx + ry)
                    } else {
                        gap - (rx - ry).abs()
                    }]
                }
            }
        }
        _ => return None,
    })
}

/// The Jacobian rows of one constraint as drawn.
fn constraint_rows(sketch: &Sketch, constraint: &Value) -> Option<Vec<Vec<f64>>> {
    rows_at(sketch, constraint, &sketch.start)
}

/// The Jacobian rows of one constraint at `v`, by central differences.
fn rows_at(sketch: &Sketch, constraint: &Value, v: &[f64]) -> Option<Vec<Vec<f64>>> {
    let n = sketch.start.len();
    let mut v = v.to_vec();
    residuals(sketch, constraint, &v)?;
    let mut columns: Vec<Vec<f64>> = Vec::with_capacity(n);
    for k in 0..n {
        let at = v[k];
        v[k] = at + STEP;
        let up = residuals(sketch, constraint, &v)?;
        v[k] = at - STEP;
        let down = residuals(sketch, constraint, &v)?;
        v[k] = at;
        columns.push(
            up.iter()
                .zip(&down)
                .map(|(u, d)| (u - d) / (2.0 * STEP))
                .collect(),
        );
    }
    Some(
        (0..columns.first().map_or(0, Vec::len))
            .map(|equation| columns.iter().map(|c| c[equation]).collect())
            .collect(),
    )
}

/// The Jacobian rows of every equation.
fn jacobian(sketch: &Sketch, constraints: &[&Value]) -> Option<Vec<Vec<f64>>> {
    let n = sketch.start.len();
    let mut rows: Vec<Vec<f64>> = Vec::new();
    for constraint in constraints {
        rows.extend(constraint_rows(sketch, constraint)?);
    }
    // An arc's end points lie on its circle about the center.
    for shape in sketch.shapes.iter().flatten() {
        if let Shape::Arc(c, a, b) = *shape {
            let residual = |v: &[f64]| {
                norm(sub(point(v, a), point(v, c))) - norm(sub(point(v, b), point(v, c)))
            };
            let mut v = sketch.start.clone();
            let mut row = vec![0.0; n];
            for (k, cell) in row.iter_mut().enumerate() {
                let at = v[k];
                v[k] = at + STEP;
                let up = residual(&v);
                v[k] = at - STEP;
                let down = residual(&v);
                v[k] = at;
                *cell = (up - down) / (2.0 * STEP);
            }
            rows.push(row);
        }
    }
    // Fixed unknowns do not move.
    for (k, held) in sketch.fixed.iter().enumerate() {
        if *held {
            let mut row = vec![0.0; n];
            row[k] = 1.0;
            rows.push(row);
        }
    }
    Some(rows)
}

/// Row-reduces `rows` in place; the columns without a pivot are the free directions.
fn free_columns(rows: &mut [Vec<f64>], n: usize) -> Vec<usize> {
    let mut pivots = Vec::new();
    let mut row = 0;
    for column in 0..n {
        let Some(best) = (row..rows.len())
            .max_by(|&x, &y| rows[x][column].abs().total_cmp(&rows[y][column].abs()))
        else {
            break;
        };
        if rows[best][column].abs() <= PIVOT {
            continue;
        }
        rows.swap(row, best);
        let pivot = rows[row][column];
        for cell in &mut rows[row] {
            *cell /= pivot;
        }
        let reduced = rows[row].clone();
        for (other, target) in rows.iter_mut().enumerate() {
            if other != row {
                let factor = target[column];
                if factor != 0.0 {
                    for (cell, from) in target.iter_mut().zip(&reduced) {
                        *cell -= factor * from;
                    }
                }
            }
        }
        pivots.push(column);
        row += 1;
    }
    (0..n).filter(|c| !pivots.contains(c)).collect()
}

/// The mark of a dimension [`keep_dimensions`] judges: `false` where the number the source
/// states is not what the sketch measures.
pub(super) const STATED: &str = "_stated";

/// A row of unit length that the basis does not span has at least this much left over.
const INDEPENDENT: f64 = 1e-6;

/// Adds to the orthonormal `basis` what `row` states beyond it. Returns whether it states
/// anything.
fn extend(basis: &mut Vec<Vec<f64>>, mut row: Vec<f64>) -> bool {
    let length = row.iter().map(|c| c * c).sum::<f64>().sqrt();
    if !length.is_finite() || length <= PIVOT {
        return false;
    }
    row.iter_mut().for_each(|c| *c /= length);
    for held in basis.iter() {
        let along: f64 = row.iter().zip(held).map(|(a, b)| a * b).sum();
        row.iter_mut().zip(held).for_each(|(a, b)| *a -= along * b);
    }
    let left = row.iter().map(|c| c * c).sum::<f64>().sqrt();
    if left <= INDEPENDENT {
        return false;
    }
    row.iter_mut().for_each(|c| *c /= left);
    basis.push(row);
    true
}

/// A constraint as [`residuals`] models it: two points level or one above the other state the
/// same equation as a distance along the other axis.
fn modeled(constraint: &Value) -> Value {
    let mut constraint = constraint.clone();
    let kind = match constraint.get("type").and_then(Value::as_str) {
        Some("horizontal_points") => "distance_y",
        Some("vertical_points") => "distance_x",
        _ => return constraint,
    };
    if let Some(fields) = constraint.as_object_mut() {
        fields.insert("type".to_owned(), json!(kind));
    }
    constraint
}

/// What the constraints that are not judged already state, as an orthonormal basis.
fn stated_basis(sketch: &Sketch, constraints: &[Value]) -> Option<Vec<Vec<f64>>> {
    let others: Vec<Value> = constraints
        .iter()
        .filter(|c| c.get(STATED).is_none())
        .filter(|c| c.get("driven").and_then(Value::as_bool) != Some(true))
        .map(modeled)
        .collect();
    let mut basis = Vec::new();
    for row in jacobian(sketch, &others.iter().collect::<Vec<_>>())? {
        extend(&mut basis, row);
    }
    Some(basis)
}

/// Why a dimension marked [`STATED`] is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unkept {
    /// Its number is not the one the sketch measures.
    Disagrees,
    /// The other constraints already fix what it measures.
    Held,
    /// This analysis cannot tell whether the other constraints already fix it.
    Unchecked,
}

/// Judges the dimensions marked [`STATED`], in their order, and finds each one that would
/// over-constrain the sketch or move it: its number is not the sketch's, or the other
/// constraints already fix what it measures. Where this analysis cannot model the sketch,
/// that is not ruled out, so each driving one goes. A driven dimension drives nothing and
/// stays. The geometry is only read. Returns the index of each and why, in ascending order.
pub(super) fn unkept(
    points: &[Value],
    curves: &[Value],
    constraints: &[Value],
) -> Vec<(usize, Unkept)> {
    if !constraints.iter().any(|c| c.get(STATED).is_some()) {
        return Vec::new();
    }
    let sketch = Sketch::read(points, curves, true);
    let mut basis = sketch
        .as_ref()
        .and_then(|sketch| stated_basis(sketch, constraints));
    let mut out = Vec::new();
    for (at, constraint) in constraints.iter().enumerate() {
        let Some(agrees) = constraint.get(STATED) else {
            continue;
        };
        if agrees.as_bool() != Some(true) {
            out.push((at, Unkept::Disagrees));
            continue;
        }
        if constraint.get("driven").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let (Some(sketch), Some(basis)) = (sketch.as_ref(), basis.as_mut()) else {
            out.push((at, Unkept::Unchecked));
            continue;
        };
        let Some(rows) = constraint_rows(sketch, constraint) else {
            out.push((at, Unkept::Unchecked));
            continue;
        };
        // Every equation must be new: a dimension holds one.
        let held = basis.len();
        let independent = !rows.is_empty() && rows.into_iter().all(|row| extend(basis, row));
        if !independent {
            basis.truncate(held);
            out.push((at, Unkept::Held));
        }
    }
    out
}

/// Removes what [`unkept`] finds, and the [`STATED`] marks. Returns how many were removed.
pub(crate) fn keep_dimensions(
    points: &[Value],
    curves: &[Value],
    constraints: &mut Vec<Value>,
) -> usize {
    let gone = unkept(points, curves, constraints);
    let before = constraints.len();
    let mut at = 0;
    constraints.retain_mut(|constraint| {
        if let Some(fields) = constraint.as_object_mut() {
            fields.remove(STATED);
        }
        at += 1;
        gone.binary_search_by_key(&(at - 1), |(index, _)| *index)
            .is_err()
    });
    let removed = before - constraints.len();
    if removed > 0 {
        for (at, constraint) in constraints.iter_mut().enumerate() {
            if let Some(fields) = constraint.as_object_mut() {
                fields.insert("id".to_owned(), json!(format!("k{}", at + 1)));
            }
        }
    }
    removed
}

/// Maximum residual (mm) for the solved-sketch relation check. This does not change the
/// point-joining tolerance or the stricter checks of dimensions and sketch axes.
const SHOWN: f64 = 1e-2;

/// The relations [`unshown`] judges. Dimensions and patterns are measured where they are mapped.
const RELATIONS: [&str; 14] = [
    "coincident",
    "collinear",
    "concentric",
    "equal",
    "horizontal",
    "horizontal_points",
    "midpoint",
    "parallel",
    "perpendicular",
    "point_on_curve",
    "symmetric",
    "tangent",
    "vertical",
    "vertical_points",
];

/// How far (mm) the sketch as drawn is from what the relation `constraint` states. `None` for a
/// relation this analysis does not model.
fn miss(sketch: &Sketch, constraint: &Value) -> Option<f64> {
    let constraint = modeled(constraint);
    let v = &sketch.start;
    let off = residuals(sketch, &constraint, v)?;
    let kind = constraint.get("type")?.as_str()?;
    let length = |key: &str| match sketch.shape(index(&constraint, key)?)? {
        Shape::Line(x, y) => Some(norm(sub(point(v, y), point(v, x)))),
        _ => None,
    };
    // These residuals are products with a line's length. Divided by the longer line, what is left
    // is how far the end of the shorter one is off.
    let scale = match kind {
        "parallel" | "perpendicular" => length("a")?.max(length("b")?),
        "collinear" => length("a")?,
        _ => 1.0,
    };
    // The first equation of a tangency is the whole of it; the others only sharpen it.
    let off = if kind == "tangent" {
        off.get(..1)?
    } else {
        off.as_slice()
    };
    let worst = off.iter().fold(0.0_f64, |most, by| most.max(by.abs()));
    (scale > 1e-12).then_some(worst / scale)
}

/// The relations that the solved sketch does not show, by index in ascending order. A solver
/// would move the sketch until they hold. One this analysis does not model is not named.
pub(super) fn unshown(points: &[Value], curves: &[Value], constraints: &[Value]) -> Vec<usize> {
    let judged = |c: &Value| {
        c.get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| RELATIONS.contains(&kind))
    };
    if !constraints.iter().any(judged) {
        return Vec::new();
    }
    let Some(sketch) = Sketch::read_any(points, curves, true) else {
        return Vec::new();
    };
    constraints
        .iter()
        .enumerate()
        .filter(|(_, c)| judged(c) && miss(&sketch, c).is_some_and(|off| off > SHOWN))
        .map(|(at, _)| at)
        .collect()
}

/// How far a probe moves the sketch, as a share of its size.
const REACH: f64 = 1e-2;
/// How far, as a share of the sketch's size, a constraint may drift in a probe and still count
/// as held. A constraint that only looks held at the drawn position drifts by about `REACH`
/// squared.
const DRIFT: f64 = 1e-6;
/// A probe has settled once every constraint is met to this share of the sketch's size.
const SETTLED: f64 = 1e-10;
/// The most corrections a probe takes.
const CORRECTIONS: usize = 20;
/// The most rounds of probes for one sketch.
const ROUNDS: usize = 8;

/// The size of the sketch as drawn, never zero.
fn size(sketch: &Sketch) -> f64 {
    let mut most: f64 = 0.0;
    for axis in 0..2 {
        // The points come first among the unknowns; a radius counts with them.
        let at = sketch.start.iter().skip(axis).step_by(2);
        let (low, high) = at.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
            (low.min(*v), high.max(*v))
        });
        most = most.max(high - low);
    }
    if most.is_finite() && most > 1e-6 {
        most
    } else {
        1.0
    }
}

/// What `constraint` states at `v`, less what it states as drawn.
fn change(sketch: &Sketch, constraint: &Value, v: &[f64]) -> Option<Vec<f64>> {
    let now = residuals(sketch, constraint, v)?;
    let drawn = residuals(sketch, constraint, &sketch.start)?;
    Some(now.iter().zip(&drawn).map(|(a, b)| a - b).collect())
}

/// The sketch moved a little along the freedom that `held` leaves it, with everything in `held`
/// still met; the drawn position when there is no such freedom. `None` when no such position was
/// found. The same `turn` always moves it the same way.
fn moved(sketch: &Sketch, held: &[Value], turn: usize) -> Option<Vec<f64>> {
    let n = sketch.start.len();
    let scale = size(sketch);
    let equations = |v: &[f64]| -> Option<Vec<(Vec<f64>, f64)>> {
        let here = Sketch {
            shapes: sketch.shapes.clone(),
            start: v.to_vec(),
            fixed: sketch.fixed.clone(),
        };
        let mut out = Vec::new();
        for constraint in held {
            let away = change(sketch, constraint, v)?;
            out.extend(rows_at(sketch, constraint, v)?.into_iter().zip(away));
        }
        // What no constraint states: arcs stay arcs, and what is fixed stays.
        let implied = jacobian(&here, &[])?;
        let mut away = Vec::new();
        for shape in sketch.shapes.iter().flatten() {
            if let Shape::Arc(c, a, b) = *shape {
                away.push(
                    norm(sub(point(v, a), point(v, c))) - norm(sub(point(v, b), point(v, c))),
                );
            }
        }
        for (k, fixed) in sketch.fixed.iter().enumerate() {
            if *fixed {
                away.push(v[k] - sketch.start[k]);
            }
        }
        out.extend(implied.into_iter().zip(away));
        Some(out)
    };
    let mut basis = Vec::new();
    for (row, _) in equations(&sketch.start)? {
        extend(&mut basis, row);
    }
    let mut step: Vec<f64> = (0..n)
        .map(|k| ((k + 1) as f64 * 12.9898 + (turn + 1) as f64 * 78.233).sin())
        .collect();
    // Twice, so that rounding leaves nothing along the basis.
    for _ in 0..2 {
        for row in &basis {
            let along = product(&step, row);
            step.iter_mut().zip(row).for_each(|(a, b)| *a -= along * b);
        }
    }
    let longest = step.iter().fold(0.0_f64, |most, c| most.max(c.abs()));
    if longest <= INDEPENDENT {
        return Some(sketch.start.clone());
    }
    let mut v: Vec<f64> = sketch
        .start
        .iter()
        .zip(&step)
        .map(|(at, by)| at + by / longest * scale * REACH)
        .collect();
    for _ in 0..CORRECTIONS {
        // The shortest step that meets every equation, built one new direction at a time.
        let mut met: Vec<(Vec<f64>, f64)> = Vec::new();
        let mut worst: f64 = 0.0;
        for (mut row, away) in equations(&v)? {
            let length = product(&row, &row).sqrt();
            if !length.is_finite() || !away.is_finite() {
                return None;
            }
            if length <= PIVOT {
                if away.abs() > SETTLED * scale {
                    return None;
                }
                continue;
            }
            row.iter_mut().for_each(|c| *c /= length);
            let mut need = -away / length;
            worst = worst.max(need.abs());
            for (held, by) in &met {
                let along = product(&row, held);
                row.iter_mut().zip(held).for_each(|(a, b)| *a -= along * b);
                need -= along * by;
            }
            let left = product(&row, &row).sqrt();
            if left > INDEPENDENT {
                row.iter_mut().for_each(|c| *c /= left);
                met.push((row, need / left));
            }
        }
        if worst <= SETTLED * scale {
            return Some(v);
        }
        for (row, by) in &met {
            v.iter_mut().zip(row).for_each(|(at, c)| *at += by * c);
        }
    }
    None
}

fn product(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Whether `constraint` still holds where a probe moved the sketch to.
fn still_held(sketch: &Sketch, constraint: &Value, v: &[f64]) -> bool {
    let (Some(rows), Some(away)) = (
        rows_at(sketch, constraint, &sketch.start),
        change(sketch, constraint, v),
    ) else {
        return false;
    };
    let limit = DRIFT * size(sketch);
    rows.iter().zip(&away).all(|(row, away)| {
        let length = product(row, row).sqrt();
        length > PIVOT && (away / length).abs() <= limit
    })
}

/// The driving dimensions that the rest of the sketch already holds, by index in ascending
/// order. A dimension is named only when the others keep its value wherever the sketch can still
/// move, not only as drawn. The relations count first, then the dimensions a parameter drives,
/// then the other ones, each in their order, so the same sketch always names the same ones.
/// Dimensions marked [`STATED`] are for [`keep_dimensions`]. Empty for a sketch this analysis
/// does not read; a constraint it does not model holds nothing here.
pub(super) fn held_dimensions(
    points: &[Value],
    curves: &[Value],
    constraints: &[Value],
) -> Vec<usize> {
    let drives = |c: &Value| c.get("driven").and_then(Value::as_bool) != Some(true);
    let sizes = |c: &Value| c.get("value").is_some();
    if !constraints
        .iter()
        .any(|c| sizes(c) && drives(c) && c.get(STATED).is_none())
    {
        return Vec::new();
    }
    let Some(sketch) = Sketch::read(points, curves, true) else {
        return Vec::new();
    };
    let Some(implied) = jacobian(&sketch, &[]) else {
        return Vec::new();
    };
    let mut basis = Vec::new();
    for row in implied {
        extend(&mut basis, row);
    }
    let mut order: Vec<(u8, usize)> = constraints
        .iter()
        .enumerate()
        .filter(|(_, c)| drives(c) && c.get(STATED).is_none())
        .map(|(at, c)| {
            let named = c.get("param").is_some() || c.get("half_of").is_some();
            (u8::from(sizes(c)) + u8::from(sizes(c) && !named), at)
        })
        .collect();
    order.sort_unstable();
    let mut held: Vec<Value> = Vec::new();
    let mut spare: Vec<(usize, Value)> = Vec::new();
    for (rank, at) in order {
        let constraint = modeled(&constraints[at]);
        let Some(rows) = constraint_rows(&sketch, &constraint) else {
            continue;
        };
        // A dimension at a position where it has no direction is not judged.
        let judged =
            rank > 0 && !rows.is_empty() && rows.iter().all(|row| product(row, row).sqrt() > PIVOT);
        let mut news = false;
        for row in rows {
            news |= extend(&mut basis, row);
        }
        if judged && !news {
            spare.push((at, constraint));
        } else {
            held.push(constraint);
        }
    }
    // One that a probe moves is no spare one: it holds the sketch with the others from then on.
    for _ in 0..ROUNDS {
        if spare.is_empty() {
            break;
        }
        let Some(probes) = (0..2)
            .map(|turn| moved(&sketch, &held, turn))
            .collect::<Option<Vec<_>>>()
        else {
            return Vec::new();
        };
        let loose = spare
            .iter()
            .position(|(_, c)| !probes.iter().all(|v| still_held(&sketch, c, v)));
        let Some(loose) = loose else {
            let mut out: Vec<usize> = spare.into_iter().map(|(at, _)| at).collect();
            out.sort_unstable();
            return out;
        };
        held.push(spare.remove(loose).1);
    }
    Vec::new()
}

/// The dimensions that hold what the sketch's constraints leave free, as SolidCraft
/// constraints appended after `constraints`. Empty when the sketch has no parameter-driven
/// dimension, is fully determined, or uses a curve or constraint this analysis does not model.
pub(crate) fn holds(points: &[Value], curves: &[Value], constraints: &[Value]) -> Vec<Value> {
    // `half_of` marks a dimension that gets its own parameter after mapping.
    if !constraints
        .iter()
        .any(|c| c.get("param").is_some() || c.get("half_of").is_some())
    {
        return Vec::new();
    }
    let Some(sketch) = Sketch::read(points, curves, false) else {
        return Vec::new();
    };
    let active: Vec<&Value> = constraints
        .iter()
        .filter(|c| c.get("driven").and_then(Value::as_bool) != Some(true))
        .collect();
    let n = sketch.start.len();
    let Some(mut rows) = jacobian(&sketch, &active) else {
        return Vec::new();
    };
    let mut probe = rows.clone();
    if free_columns(&mut probe, n).len() > MAX_HELD {
        return Vec::new();
    }
    let mut out = Vec::new();
    let origin =
        |p: usize| sketch.start[2 * p].abs() <= 1e-9 && sketch.start[2 * p + 1].abs() <= 1e-9;
    // Each pass holds one free point or coordinate, then reduces again with that hold in.
    for _ in 0..n {
        let mut work = rows.clone();
        let free: Vec<usize> = free_columns(&mut work, n)
            .into_iter()
            .filter(|&c| c < 2 * points.len())
            .collect();
        // A loose point sitting on the sketch origin is tied to it; any other loose point
        // has a coordinate held at its drawn distance (a zero distance is no dimension).
        let tied = (1..points.len()).filter(|&p| origin(p)).find(|&p| {
            let mut trial = rows.clone();
            for axis in 0..2 {
                let mut row = vec![0.0; n];
                row[2 * p + axis] = 1.0;
                trial.push(row);
            }
            free_columns(&mut trial, n).len() < free_columns(&mut work.clone(), n).len()
        });
        if let Some(point) = tied {
            out.push(json!({"type": "coincident", "p": point, "q": 0}));
            for axis in 0..2 {
                let mut row = vec![0.0; n];
                row[2 * point + axis] = 1.0;
                rows.push(row);
            }
            continue;
        }
        let Some(&column) = free.iter().find(|&&c| sketch.start[c].abs() > 1e-9) else {
            break;
        };
        let (point, axis) = (column / 2, column % 2);
        let value = sketch.start[column];
        let kind = ["distance_x", "distance_y"][axis];
        let (p, q) = if value > 0.0 { (0, point) } else { (point, 0) };
        out.push(json!({"type": kind, "p": p, "q": q, "value": value.abs()}));
        let mut row = vec![0.0; n];
        row[column] = 1.0;
        rows.push(row);
    }
    out
}

/// How many unknowns a sketch's constraints leave free, for tests of written sketches.
#[cfg(test)]
pub(super) fn freedom(points: &[Value], curves: &[Value], constraints: &[Value]) -> Option<usize> {
    let sketch = Sketch::read(points, curves, false)?;
    let active: Vec<Value> = constraints.iter().map(modeled).collect();
    let mut rows = jacobian(&sketch, &active.iter().collect::<Vec<_>>())?;
    Some(free_columns(&mut rows, sketch.start.len()).len())
}

/// The sketch at another position that its constraints allow, for tests that a constraint
/// still states what its source did: the points, then the radius of each circle.
#[cfg(test)]
pub(super) fn elsewhere(
    points: &[Value],
    curves: &[Value],
    constraints: &[Value],
    turn: usize,
) -> Option<(Vec<[f64; 2]>, Vec<f64>)> {
    let sketch = Sketch::read(points, curves, false)?;
    let held: Vec<Value> = constraints.iter().map(modeled).collect();
    let v = moved(&sketch, &held, turn)?;
    let (at, radii) = v.split_at(2 * points.len());
    Some((at.chunks(2).map(|p| [p[0], p[1]]).collect(), radii.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(id: &str, x: f64, y: f64) -> Value {
        json!({"id": id, "pos": [x, y], "fixed": id == "origin"})
    }

    fn stated(mut constraint: Value, agrees: bool) -> Value {
        constraint[STATED] = json!(agrees);
        constraint
    }

    /// A 4 by 1 step: a line along x from the origin, then one down.
    fn step() -> (Vec<Value>, Vec<Value>) {
        let points = vec![
            point("origin", 0.0, 0.0),
            point("p1", 0.0, 0.0),
            point("p2", 4.0, 0.0),
            point("p3", 4.0, -1.0),
        ];
        let curves = vec![
            json!({"type": "line", "a": 1, "b": 2}),
            json!({"type": "line", "a": 2, "b": 3}),
        ];
        (points, curves)
    }

    #[test]
    fn redundant_and_disagreeing_dimensions_are_removed() {
        let (points, curves) = step();
        let mut constraints = vec![
            json!({"type": "coincident", "p": 1, "q": 0}),
            json!({"type": "horizontal", "l": 0}),
            json!({"type": "vertical", "l": 1}),
            stated(
                json!({"type": "distance_x", "p": 1, "q": 2, "value": 4.0}),
                true,
            ),
            // The width again, as the line's length.
            stated(json!({"type": "length", "l": 0, "value": 4.0}), true),
            // The source states another number than the sketch measures.
            stated(json!({"type": "length", "l": 1, "value": 1.0}), false),
            stated(json!({"type": "length", "l": 1, "value": 1.0}), true),
        ];
        let before = points.clone();
        assert_eq!(keep_dimensions(&points, &curves, &mut constraints), 2);
        assert_eq!(points, before);
        let kept: Vec<&str> = constraints
            .iter()
            .filter_map(|c| c["type"].as_str())
            .collect();
        assert_eq!(
            kept,
            [
                "coincident",
                "horizontal",
                "vertical",
                "distance_x",
                "length"
            ]
        );
        assert_eq!(constraints[4]["id"], "k5");
        assert!(constraints.iter().all(|c| c.get(STATED).is_none()));
    }

    #[test]
    fn level_points_count_as_held_and_a_driven_dimension_stays() {
        let (points, curves) = step();
        let mut constraints = vec![
            json!({"type": "horizontal_points", "p": 1, "q": 2}),
            // Level points already make the line horizontal, so its ends are 0 apart in y.
            stated(
                json!({"type": "distance_y", "p": 1, "q": 2, "value": 0.0}),
                true,
            ),
            stated(
                json!({"type": "length", "l": 0, "value": 4.0, "driven": true}),
                true,
            ),
        ];
        assert_eq!(keep_dimensions(&points, &curves, &mut constraints), 1);
        assert_eq!(constraints.len(), 2);
        assert_eq!(constraints[1]["driven"], true);
    }

    #[test]
    fn a_dimension_that_cannot_be_checked_is_removed() {
        let (points, curves) = step();
        let mut constraints = vec![
            json!({"type": "smooth", "a": 0, "b": 1}),
            stated(json!({"type": "length", "l": 0, "value": 4.0}), true),
        ];
        assert_eq!(keep_dimensions(&points, &curves, &mut constraints), 1);
        assert_eq!(constraints.len(), 1);
    }

    #[test]
    fn a_point_sliding_along_a_dimensioned_edge_is_held() {
        // A step profile: the notch corner (3) only lies on the vertical through point 2,
        // so its height is free while the width is dimensioned.
        let points = vec![
            point("origin", 0.0, 0.0),
            point("p1", 0.0, 0.0),
            point("p2", 4.0, 0.0),
            point("p3", 4.0, -1.0),
        ];
        let curves = vec![
            json!({"type": "line", "a": 1, "b": 2}),
            json!({"type": "line", "a": 2, "b": 3}),
        ];
        let constraints = vec![
            json!({"type": "coincident", "p": 1, "q": 0}),
            json!({"type": "horizontal", "l": 0}),
            json!({"type": "vertical", "l": 1}),
            json!({"type": "distance_x", "p": 1, "q": 2, "value": 4.0, "param": "W"}),
        ];
        let held = holds(&points, &curves, &constraints);
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0]["type"], "distance_y");
        assert_eq!(held[0]["q"], 0);
        assert_eq!(held[0]["p"], 3);
        assert_eq!(held[0]["value"], 1.0);
        assert!(held[0].get("param").is_none());
    }

    #[test]
    fn a_determined_sketch_gains_no_hold() {
        let points = vec![
            point("origin", 0.0, 0.0),
            point("p1", 0.0, 0.0),
            point("p2", 4.0, 0.0),
        ];
        let curves = vec![json!({"type": "line", "a": 1, "b": 2})];
        let constraints = vec![
            json!({"type": "coincident", "p": 1, "q": 0}),
            json!({"type": "horizontal", "l": 0}),
            json!({"type": "distance_x", "p": 1, "q": 2, "value": 4.0, "param": "W"}),
        ];
        assert!(holds(&points, &curves, &constraints).is_empty());
    }

    #[test]
    fn a_sketch_without_a_parameter_is_left_alone() {
        let points = vec![
            point("origin", 0.0, 0.0),
            point("p1", 1.0, 1.0),
            point("p2", 4.0, 0.0),
        ];
        let curves = vec![json!({"type": "line", "a": 1, "b": 2})];
        assert!(holds(&points, &curves, &[]).is_empty());
    }

    #[test]
    fn an_unmodeled_constraint_leaves_the_sketch_alone() {
        let points = vec![
            point("origin", 0.0, 0.0),
            point("p1", 1.0, 1.0),
            point("p2", 4.0, 0.0),
        ];
        let curves = vec![json!({"type": "line", "a": 1, "b": 2})];
        let constraints = vec![
            json!({"type": "smooth", "a": 0, "b": 0}),
            json!({"type": "distance_x", "p": 1, "q": 2, "value": 3.0, "param": "W"}),
        ];
        assert!(holds(&points, &curves, &constraints).is_empty());
    }

    #[test]
    fn a_patterned_copy_does_not_stop_the_holds() {
        let points = vec![
            json!({"id":"origin","pos":[0.0,0.0],"fixed":true}),
            json!({"id":"p1","pos":[1.0,1.0],"fixed":false}),
            json!({"id":"p2","pos":[3.0,1.0],"fixed":false}),
        ];
        let constraints = vec![
            json!({"type":"distance_x","p":0,"q":1,"value":1.0,"param":"W"}),
            json!({"type":"pattern_point","p":1,"q":2,"center":null,"angle":0.0,
                "offset":[2.0,0.0],"directions":[null,null]}),
        ];
        // The height of the seed is the one freedom; the copy follows it.
        assert_eq!(holds(&points, &[], &constraints).len(), 1);
    }

    /// A 40 by 30 rectangle with its first corner on the origin, turned by `turn` radians and
    /// scaled, with its sides square to each other.
    fn block(turn: f64, scale: f64) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
        let at = |x: f64, y: f64| {
            [
                (x * turn.cos() - y * turn.sin()) * scale,
                (x * turn.sin() + y * turn.cos()) * scale,
            ]
        };
        let mut points = vec![point("origin", 0.0, 0.0)];
        for (x, y) in [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)] {
            let [x, y] = at(x, y);
            points.push(point("p", x, y));
        }
        let curves = [(1, 2), (2, 3), (3, 4), (4, 1)]
            .iter()
            .map(|(a, b)| json!({"type": "line", "a": a, "b": b}))
            .collect();
        let relations = vec![
            json!({"type": "coincident", "p": 1, "q": 0}),
            json!({"type": "parallel", "a": 0, "b": 2}),
            json!({"type": "parallel", "a": 1, "b": 3}),
            json!({"type": "perpendicular", "a": 0, "b": 1}),
        ];
        (points, curves, relations)
    }

    #[test]
    fn a_dimension_the_others_hold_is_found_however_the_sketch_lies() {
        for (turn, scale) in [(0.0, 1.0), (0.5236, 1.0), (0.5236, 2.54), (2.0, 0.1)] {
            let (points, curves, mut constraints) = block(turn, scale);
            assert_eq!(freedom(&points, &curves, &constraints), Some(3));
            constraints.push(json!({"type": "length", "l": 2, "value": 40.0 * scale}));
            constraints.push(json!({"type": "length", "l": 1, "value": 30.0 * scale}));
            constraints
                .push(json!({"type": "length", "l": 0, "value": 40.0 * scale, "param": "W"}));
            // The named width stays, though the other one comes first.
            assert_eq!(
                held_dimensions(&points, &curves, &constraints),
                [4],
                "{turn} {scale}"
            );
            // A reference dimension drives nothing, so it is never too many.
            constraints[4]["driven"] = json!(true);
            assert!(held_dimensions(&points, &curves, &constraints).is_empty());
        }
    }

    #[test]
    fn relations_that_agree_are_never_named() {
        let (points, curves, mut constraints) = block(0.0, 1.0);
        constraints.push(json!({"type": "horizontal", "l": 0}));
        constraints.push(json!({"type": "horizontal", "l": 2}));
        constraints.push(json!({"type": "length", "l": 0, "value": 40.0}));
        assert!(held_dimensions(&points, &curves, &constraints).is_empty());
    }

    #[test]
    fn a_dimension_that_only_looks_held_as_drawn_stays() {
        // A point of the line touches the circle: as drawn the point's distance from the center
        // follows from the tangency, but the point can slide along the line.
        let points = vec![
            point("origin", 0.0, 0.0),
            point("p1", -10.0, 5.0),
            point("p2", 10.0, 5.0),
            point("p3", 0.0, 5.0),
        ];
        let curves = vec![
            json!({"type": "line", "a": 1, "b": 2}),
            json!({"type": "circle", "c": 0, "r": 5.0}),
        ];
        let constraints = vec![
            json!({"type": "tangent", "a": 0, "b": 1}),
            json!({"type": "point_on_curve", "p": 3, "c": 0}),
            json!({"type": "radius", "c": 1, "value": 5.0, "param": "R"}),
            json!({"type": "distance", "p": 0, "q": 3, "value": 5.0}),
        ];
        assert!(held_dimensions(&points, &curves, &constraints).is_empty());
        // Once the point is held above the center, the distance says nothing new.
        let mut settled = constraints;
        settled.push(json!({"type": "vertical_points", "p": 0, "q": 3}));
        settled.push(json!({"type": "horizontal", "l": 0}));
        assert_eq!(held_dimensions(&points, &curves, &settled), [3]);
    }

    #[test]
    fn only_relations_the_drawn_sketch_misses_are_unshown() {
        for (turn, scale) in [(0.0, 1.0), (0.5236, 1.0), (0.5236, 25.4)] {
            let (points, curves, mut constraints) = block(turn, scale);
            assert!(unshown(&points, &curves, &constraints).is_empty());
            // 40 beside 30, side by side taken as square, and square taken as side by side.
            constraints.push(json!({"type": "equal", "a": 0, "b": 1}));
            constraints.push(json!({"type": "perpendicular", "a": 0, "b": 2}));
            constraints.push(json!({"type": "parallel", "a": 0, "b": 1}));
            // Neither a dimension nor a kind that is not modeled is a relation that is off.
            constraints.push(json!({"type": "length", "l": 0, "value": 3.0}));
            constraints.push(json!({"type": "smooth", "a": 0, "b": 1}));
            assert_eq!(unshown(&points, &curves, &constraints), [4, 5, 6]);
        }
    }

    #[test]
    fn a_relation_within_the_solved_sketch_check_is_shown() {
        for (rise, expected) in [(0.005, vec![]), (0.05, vec![0, 1])] {
            let points = vec![
                point("origin", 0.0, 0.0),
                point("p1", 1.0, 1.0),
                point("p2", 101.0, 1.0 + rise),
            ];
            let curves = vec![json!({"type": "line", "a": 1, "b": 2})];
            let constraints = vec![
                json!({"type": "horizontal", "l": 0}),
                json!({"type": "horizontal_points", "p": 1, "q": 2}),
            ];
            assert_eq!(unshown(&points, &curves, &constraints), expected);
        }
    }

    #[test]
    fn relations_are_judged_in_a_sketch_too_large_to_reduce() {
        let mut points = vec![point("origin", 0.0, 0.0)];
        let mut curves = Vec::new();
        for n in 0..MAX_UNKNOWNS {
            points.push(point("p", n as f64, 0.0));
            points.push(point("p", n as f64, 5.0));
            curves.push(json!({"type": "line", "a": 2 * n + 1, "b": 2 * n + 2}));
        }
        let constraints = vec![
            json!({"type": "vertical", "l": 200}),
            json!({"type": "horizontal", "l": 201}),
        ];
        assert_eq!(unshown(&points, &curves, &constraints), [1]);
    }

    #[test]
    fn a_probe_keeps_what_the_sketch_holds() {
        let (points, curves, mut constraints) = block(0.3, 1.0);
        constraints.push(json!({"type": "length", "l": 0, "value": 40.0}));
        let (at, _) = elsewhere(&points, &curves, &constraints, 0).unwrap();
        let away = |p: usize, q: usize| norm(sub(at[p], at[q]));
        assert!((away(1, 2) - 40.0).abs() < 1e-6 && (away(3, 4) - 40.0).abs() < 1e-6);
        assert!((away(1, 3) - away(2, 4)).abs() < 1e-6, "no longer square");
        assert!(
            (away(2, 3) - 30.0).abs() > 1e-3,
            "the free side did not move"
        );
        assert_eq!(elsewhere(&points, &curves, &constraints, 0).unwrap().0, at);
    }

    #[test]
    fn stated_dimensions_say_why_they_go() {
        let (points, curves) = step();
        let constraints = vec![
            json!({"type": "coincident", "p": 1, "q": 0}),
            stated(json!({"type": "length", "l": 0, "value": 4.0}), true),
            stated(json!({"type": "length", "l": 0, "value": 4.0}), true),
            stated(json!({"type": "length", "l": 1, "value": 1.0}), false),
            stated(
                json!({"type": "smooth", "a": 0, "b": 1, "value": 1.0}),
                true,
            ),
        ];
        assert_eq!(
            unkept(&points, &curves, &constraints),
            [
                (2, Unkept::Held),
                (3, Unkept::Disagrees),
                (4, Unkept::Unchecked)
            ]
        );
    }

    #[test]
    fn an_arc_sweep_takes_one_freedom_past_a_half_turn() {
        // A 270 degree arc about the origin.
        let points = vec![
            point("origin", 0.0, 0.0),
            point("p1", 5.0, 0.0),
            point("p2", 0.0, -5.0),
        ];
        let curves = vec![json!({"type": "arc", "c": 0, "a": 1, "b": 2})];
        assert_eq!(freedom(&points, &curves, &[]), Some(3));
        let sweep = json!({"type": "arc_sweep", "c": 0, "value": 4.71238898038469});
        assert_eq!(freedom(&points, &curves, &[sweep]), Some(2));
    }
}
