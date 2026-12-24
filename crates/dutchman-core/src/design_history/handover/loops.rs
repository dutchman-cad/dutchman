//! Closed boundaries, walked piece by piece: outer ones counterclockwise, holes clockwise.

use serde_json::{json, Value};

use super::super::json::text;
use super::geometry::{self, number, P2};
use super::Source;

/// How far (mm) the end of one piece may lie from the start of the next.
pub(super) const JOIN: f64 = 1e-4;
/// The most pieces one boundary may have.
const MAX_PIECES: usize = 4096;
/// Straight steps a curved piece is measured in, to find which way a boundary runs.
const STEPS: u32 = 64;

/// A piece of one sketch curve, from `from` to `to` along the curve, walked backward when
/// `reversed`.
struct Piece {
    id: String,
    curve: Value,
    from: f64,
    to: f64,
    reversed: bool,
}

impl Piece {
    fn at(&self, t: f64) -> Option<P2> {
        flat_point(&self.curve, t)
    }

    fn start(&self) -> Option<P2> {
        self.at(if self.reversed { self.to } else { self.from })
    }

    fn end(&self) -> Option<P2> {
        self.at(if self.reversed { self.from } else { self.to })
    }

    fn points(&self) -> Option<Vec<P2>> {
        let steps = if text(&self.curve, "kind") == Some("line") {
            1
        } else {
            STEPS
        };
        (0..=steps)
            .map(|step| {
                let part = f64::from(step) / f64::from(steps);
                let part = if self.reversed { 1.0 - part } else { part };
                self.at(self.from + (self.to - self.from) * part)
            })
            .collect()
    }
}

fn near(a: P2, b: P2) -> bool {
    let ([ax, ay], [bx, by]) = (a, b);
    (ax - bx).hypot(ay - by) <= JOIN
}

/// The whole parameter range of a sketch curve.
pub(super) fn range(curve: &Value) -> Option<(f64, f64)> {
    match text(curve, "kind")? {
        "line" => Some((0.0, 1.0)),
        "circle" => Some((0.0, std::f64::consts::TAU)),
        "ellipse" if curve.get("from").is_none() => Some((0.0, std::f64::consts::TAU)),
        "arc" | "ellipse" => Some((number(curve, "from")?, number(curve, "to")?)),
        "spline" => geometry::spline_range(curve),
        _ => None,
    }
}

/// The point of a sketch curve at parameter `t`.
pub(super) fn flat_point(curve: &Value, t: f64) -> Option<P2> {
    let p = |key: &str| -> Option<P2> {
        let [x, y] = curve.get(key)?.as_array()?.as_slice() else {
            return None;
        };
        Some([x.as_f64()?, y.as_f64()?])
    };
    match text(curve, "kind")? {
        "line" => {
            let ([ax, ay], [bx, by]) = (p("start")?, p("end")?);
            Some([ax + (bx - ax) * t, ay + (by - ay) * t])
        }
        "circle" | "arc" => {
            let [x, y] = p("center")?;
            let radius = number(curve, "radius")?;
            Some([x + radius * t.cos(), y + radius * t.sin()])
        }
        "ellipse" => {
            let [x, y] = p("center")?;
            let (sin, cos) = number(curve, "major_angle")?.sin_cos();
            let along = number(curve, "major_radius")? * t.cos();
            let across = number(curve, "minor_radius")? * t.sin();
            Some([
                x + along * cos - across * sin,
                y + along * sin + across * cos,
            ])
        }
        "spline" => {
            let point = geometry::spline_point(curve, t)?;
            let [x, y] = point.as_slice() else {
                return None;
            };
            Some([*x, *y])
        }
        _ => None,
    }
}

/// Moves the range of a piece of a round curve by whole turns, so it begins within the first turn
/// from the curve's own start.
fn into_turn(curve: &Value, first: f64, from: f64, to: f64) -> (f64, f64) {
    if !matches!(text(curve, "kind"), Some("circle" | "arc" | "ellipse")) {
        return (from, to);
    }
    // A start a rounding error before the curve's own is that start, not a turn later.
    let turns = ((from - first + 1e-9) / std::f64::consts::TAU).floor();
    let shift = turns * std::f64::consts::TAU;
    (from - shift, to - shift)
}

fn pieces(source: &Source<'_>, ring: &Value) -> Result<Vec<Piece>, String> {
    let edges = ring
        .as_array()
        .filter(|edges| !edges.is_empty() && edges.len() <= MAX_PIECES)
        .ok_or("a boundary of its profile is not stated")?;
    edges
        .iter()
        .map(|edge| {
            let id = text(edge, "entity").ok_or("a boundary piece names no curve")?;
            let row = source
                .curves
                .get(id)
                .ok_or("a boundary piece names a curve the sketch does not hold")?;
            let curve = geometry::flat_curve(row.get("geometry").unwrap_or(&Value::Null));
            let whole =
                range(&curve).ok_or("a boundary runs along a curve that is not described")?;
            let (from, to) = match edge
                .get("parameter_range")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
            {
                Some([from, to]) => from
                    .as_f64()
                    .zip(to.as_f64())
                    .filter(|(from, to)| from < to)
                    .filter(|(from, to)| {
                        !matches!(text(&curve, "kind"), Some("circle" | "arc" | "ellipse"))
                            || to - from <= std::f64::consts::TAU + 1e-9
                    })
                    .map(|(from, to)| into_turn(&curve, whole.0, from, to))
                    .ok_or("the range of a boundary piece is not readable")?,
                Some(_) => return Err("the range of a boundary piece is not readable".to_owned()),
                None => whole,
            };
            Ok(Piece {
                id: id.to_owned(),
                curve,
                from,
                to,
                reversed: edge.get("reversed").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect()
}

fn chained(pieces: &[Piece]) -> bool {
    pieces
        .iter()
        .zip(pieces.iter().cycle().skip(1))
        .all(|(a, b)| a.end().zip(b.start()).is_some_and(|(a, b)| near(a, b)))
}

/// Puts the pieces in walking order. The projection already does it for lines, arcs, circles,
/// and ellipses; a boundary with a spline can arrive in the source's order and without directions.
fn chain(mut left: Vec<Piece>) -> Result<Vec<Piece>, String> {
    if chained(&left) {
        return Ok(left);
    }
    let open = || "the pieces of a boundary do not join end to end".to_owned();
    if left.is_empty() {
        return Err(open());
    }
    let mut ordered = vec![left.remove(0)];
    while !left.is_empty() {
        let end = ordered.last().and_then(Piece::end).ok_or_else(open)?;
        let mut next = left.iter().enumerate().filter_map(|(at, piece)| {
            let (start, stop) = (piece.start()?, piece.end()?);
            if near(start, end) {
                Some((at, false))
            } else {
                near(stop, end).then_some((at, true))
            }
        });
        let (at, flip) = next.next().ok_or_else(open)?;
        if next.next().is_some() {
            return Err("the pieces of a boundary join in more than one way".to_owned());
        }
        let mut piece = left.remove(at);
        piece.reversed ^= flip;
        ordered.push(piece);
    }
    if chained(&ordered) {
        Ok(ordered)
    } else {
        Err(open())
    }
}

/// Twice the signed area: positive when the boundary runs counterclockwise.
fn turning(pieces: &[Piece]) -> Option<f64> {
    let mut points = Vec::new();
    for piece in pieces {
        points.extend(piece.points()?);
    }
    // Measured from the first point, so a boundary far from the origin keeps its precision.
    let [ox, oy] = *points.first()?;
    let area: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|([ax, ay], [bx, by])| (ax - ox) * (by - oy) - (bx - ox) * (ay - oy))
        .sum();
    (area.is_finite() && area != 0.0).then_some(area)
}

/// One boundary as this schema states it.
pub(super) fn boundary(source: &Source<'_>, ring: &Value, hole: bool) -> Result<Value, String> {
    let mut pieces = chain(pieces(source, ring)?)?;
    let area = turning(&pieces).ok_or("a boundary of its profile encloses no area")?;
    if (area < 0.0) != hole {
        pieces.reverse();
        for piece in &mut pieces {
            piece.reversed = !piece.reversed;
        }
    }
    Ok(json!(pieces
        .iter()
        .map(|piece| {
            json!({"curve": piece.id, "from": piece.from, "to": piece.to,
                "reversed": piece.reversed, "start": piece.start(), "end": piece.end()})
        })
        .collect::<Vec<_>>()))
}
