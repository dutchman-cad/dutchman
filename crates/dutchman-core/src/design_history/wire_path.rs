//! A sweep path stated as edges of the curve that a construction step made: each pick names the
//! curve's step and carries the edge's own geometry. The geometry states the path in model
//! space, so the path needs neither the curve step nor the surfaces it was made from. It becomes
//! the lines and arcs of a 3D sketch; the replayed sweep is compared with the stored body as any
//! other sweep is.
//!
//! An arc's witness states its circle and its two ends. The arc runs counter-clockwise about
//! the circle's axis from the first end to the second.

use serde_json::{json, Value};

use super::json::{kind, payload, vector, xyz};

/// The most edges one path names.
const MAX_EDGES: usize = 256;
/// The distance in millimeters within which two edge ends are one point. SolidCraft joins path
/// curves within the same distance.
const JOIN: f64 = 1e-3;

const UNSTATED: &str = "its path edge has no stated line or circular arc geometry";

/// The named picks of `selection`.
fn picks(selection: &Value) -> Option<&Vec<Value>> {
    let picks = selection.get("picks")?;
    payload(picks)
        .as_array()
        .filter(|_| kind(picks) == Some("named"))
}

/// The feature that every pick of `selection` is within, when each pick is a native edge within
/// one feature.
pub(super) fn owner(selection: &Value) -> Option<&str> {
    let mut owners = picks(selection)?.iter().map(|pick| {
        let target = pick.get("target").filter(|t| kind(t) == Some("native"))?;
        let within = payload(target).get("within")?;
        payload(within)
            .as_str()
            .filter(|_| kind(within) == Some("feature"))
    });
    let first = owners.next()??;
    owners.all(|owner| owner == Some(first)).then_some(first)
}

/// The path's edges as 3D sketch geometry, when they are one unbranched chain of lines and
/// circular arcs, or one full circle.
pub(super) fn edges(selection: &Value) -> Result<Value, String> {
    let picks = picks(selection)
        .filter(|picks| !picks.is_empty())
        .ok_or("its path is not resolved")?;
    if picks.len() > MAX_EDGES {
        return Err("its path names more edges than are projected".to_owned());
    }
    let mut geometry = Vec::with_capacity(picks.len());
    let mut ends = Vec::with_capacity(picks.len());
    for pick in picks {
        // A record the reader could not read has a native name and no geometry.
        let witness = pick.get("witness").ok_or(UNSTATED)?;
        if pick.as_object().is_none_or(|pick| {
            pick.keys()
                .any(|key| !matches!(key.as_str(), "target" | "witness"))
        }) {
            return Err("its path edge qualifiers are not supported yet".to_owned());
        }
        let (edge, edge_ends) = edge(witness)?;
        match edge_ends {
            Some(edge_ends) => ends.push(edge_ends),
            None if picks.len() == 1 => {}
            None => return Err("its path joins a full circle to other edges".to_owned()),
        }
        geometry.push(edge);
    }
    one_chain(&ends)?;
    Ok(json!({"kind":"wire_edges","value":{"edges":geometry}}))
}

type Point = [f64; 3];

fn finite(value: Option<&Value>) -> Option<Point> {
    let point = vector(value?)?;
    point.iter().all(|v| v.is_finite()).then_some(point)
}

fn sub([ax, ay, az]: Point, [bx, by, bz]: Point) -> Point {
    [ax - bx, ay - by, az - bz]
}
fn dot([ax, ay, az]: Point, [bx, by, bz]: Point) -> f64 {
    ax * bx + ay * by + az * bz
}
fn cross([ax, ay, az]: Point, [bx, by, bz]: Point) -> Point {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}
fn length([x, y, z]: Point) -> f64 {
    x.hypot(y).hypot(z)
}
fn unit(value: Point) -> Option<Point> {
    let size = length(value);
    (size.is_finite() && size > 0.0).then(|| value.map(|v| v / size))
}

/// One edge's 3D sketch geometry, and its two ends unless it is a full circle.
fn edge(witness: &Value) -> Result<(Value, Option<[Point; 2]>), String> {
    let ends = match witness.get("endpoints").filter(|v| !v.is_null()) {
        None => None,
        Some(ends) => {
            let a = finite(ends.get(0)).ok_or(UNSTATED)?;
            let b = finite(ends.get(1)).ok_or(UNSTATED)?;
            if length(sub(b, a)) <= JOIN {
                return Err("its path has an edge with no length".to_owned());
            }
            Some([a, b])
        }
    };
    let curves = witness
        .get("curves")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let circle = match curves {
        [] => {
            let [a, b] = ends.ok_or(UNSTATED)?;
            if let Some(direction) = witness.get("direction").filter(|v| !v.is_null()) {
                let direction = finite(Some(direction)).and_then(unit).ok_or(UNSTATED)?;
                if length(cross(direction, sub(b, a))) > JOIN {
                    return Err("its path edge direction differs from its ends".to_owned());
                }
            }
            return Ok((
                json!({"kind":"line","start":xyz(a),"end":xyz(b)}),
                Some([a, b]),
            ));
        }
        [circle] if kind(circle) == Some("circle") => circle,
        _ => {
            return Err(
                "its path has an edge that is neither a line nor a circular arc, which is not mapped yet"
                    .to_owned(),
            )
        }
    };
    let center = finite(circle.get("center")).ok_or(UNSTATED)?;
    let axis = finite(circle.get("axis")).and_then(unit).ok_or(UNSTATED)?;
    let radius = circle
        .get("radius")
        .and_then(Value::as_f64)
        .filter(|radius| radius.is_finite() && *radius > JOIN)
        .ok_or(UNSTATED)?;
    let Some([a, b]) = ends else {
        let reference = finite(circle.get("ref_direction"))
            .and_then(unit)
            .ok_or(UNSTATED)?;
        return Ok((
            json!({"kind":"circle","center":xyz(center),"normal":xyz(axis),
                "reference_direction":xyz(reference),"radius":radius}),
            None,
        ));
    };
    for end in [a, b] {
        let spoke = sub(end, center);
        if (length(spoke) - radius).abs() > JOIN || dot(spoke, axis).abs() > JOIN {
            return Err("its path arc ends are not on its circle".to_owned());
        }
    }
    let x = unit(sub(a, center)).ok_or(UNSTATED)?;
    let to_end = sub(b, center);
    let angle = dot(cross(axis, x), to_end)
        .atan2(dot(x, to_end))
        .rem_euclid(std::f64::consts::TAU);
    Ok((
        json!({"kind":"arc","center":xyz(center),"normal":xyz(axis),
            "reference_direction":xyz(x),"radius":radius,"start_angle":0.0,"end_angle":angle}),
        Some([a, b]),
    ))
}

/// That the edges with these ends are one chain, open or closed, with no branch.
fn one_chain(ends: &[[Point; 2]]) -> Result<(), String> {
    let refusal = || "its path edges are not one unbranched chain".to_owned();
    let meet = |a: &Point, b: &Point| length(sub(*a, *b)) <= JOIN;
    for (index, edge) in ends.iter().enumerate() {
        for end in edge {
            let others = ends
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .flat_map(|(_, edge)| edge)
                .filter(|other| meet(end, other))
                .count();
            if others > 1 {
                return Err(refusal());
            }
        }
    }
    let mut reached = vec![false; ends.len()];
    let mut open = vec![0usize];
    while let Some(index) = open.pop() {
        let (Some(done), Some(edge)) = (reached.get_mut(index), ends.get(index)) else {
            continue;
        };
        if std::mem::replace(done, true) {
            continue;
        }
        open.extend(
            ends.iter()
                .enumerate()
                .filter(|(_, other)| other.iter().any(|b| edge.iter().any(|a| meet(a, b))))
                .map(|(other, _)| other),
        );
    }
    if reached.iter().all(|done| *done) {
        Ok(())
    } else {
        Err(refusal())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
