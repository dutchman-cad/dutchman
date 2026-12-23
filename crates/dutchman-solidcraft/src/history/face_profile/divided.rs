//! The face a split by a plane divided, read from the stored result.
//!
//! Inventor names the face a split works on by an index of its own. A split of faces moves no
//! material, so when it is the last step that touches a body, the stored result still shows
//! what it did: flat faces that lie on one plane and meet along the splitting plane were one
//! face before it. That face is taken only when it is the only one the result shows, and when
//! every piece of it stays on its own side of the splitting plane.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{cross, dot, norm, outline_interior, resolved_edge, scale, sub, unit, v3};
use super::{within_turn, Context, Edge, EDGES, V3};

/// Most faces of a stored body looked at.
const BODY_FACES: usize = 10_000;
/// How far, in millimeters, a stored point may lie off a plane it is on.
const ON_PLANE: f64 = 1e-6;
/// The largest sine of the angle between two directions that are the same.
const SAME_DIRECTION: f64 = 1e-7;

const UNREAD: &str = "the stored shape's faces are not fully read, so the face its split divided is not known; that is not supported yet";
const SEVERAL: &str = "its stored shape shows more than one face that the splitting plane can have divided, and the source names the one only by an index; that is not supported yet";

/// A flat face's plane, or the kind of any other surface.
#[derive(Debug)]
enum Surface<'a> {
    Flat { origin: V3, normal: V3 },
    Curved(&'a str),
}

struct Face<'a> {
    surface: Surface<'a>,
    /// The ids of its boundary edges, over all its loops.
    edges: Vec<&'a str>,
}

/// A point inside the one face that the plane through `origin` with `normal` divided, off that
/// plane and clear of the face's boundary.
pub(in crate::history) fn point(origin: V3, normal: V3, ctx: &Context) -> Result<V3, String> {
    let normal = unit(normal).ok_or("its splitting plane has no direction")?;
    let [body] = ctx.arena("bodies") else {
        return Err("the source names its split faces only by an index, and the stored shape has more than one body or none; that is not supported yet".to_owned());
    };
    if body.get("transform").is_some_and(|t| !t.is_null()) {
        return Err("the stored body that shows its split faces is placed by a transform, which is not supported yet".to_owned());
    }
    let rows = ctx.arena("faces");
    if rows.len() > BODY_FACES {
        return Err(UNREAD.to_owned());
    }
    let faces: Vec<Face> = rows
        .iter()
        .map(|row| face(row, ctx))
        .collect::<Option<_>>()
        .ok_or(UNREAD)?;
    let mut uses: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, face) in faces.iter().enumerate() {
        for edge in &face.edges {
            uses.entry(edge).or_default().push(index);
        }
    }
    // The faces that meet along the splitting plane, as sets of pieces of one earlier face.
    let mut divided: Vec<BTreeSet<usize>> = Vec::new();
    for (edge, beside) in &uses {
        let &[a, b] = beside.as_slice() else {
            continue;
        };
        let (Some(first), Some(second)) = (faces.get(a), faces.get(b)) else {
            continue;
        };
        if a == b || !one_surface(&first.surface, &second.surface) {
            continue;
        }
        let edge = ctx.row("edges", edge).ok_or(UNREAD)?;
        if !lies_on(edge, origin, normal, ctx) {
            continue;
        }
        match &first.surface {
            // A face on the splitting plane itself is not divided by it.
            Surface::Flat { normal: face, .. } if parallel(*face, normal) => continue,
            Surface::Flat { .. } => {}
            Surface::Curved(_) => {
                return Err("the splitting plane can have divided a curved face, and the source names its split faces only by an index; that is not supported yet".to_owned());
            }
        }
        let mut pieces = BTreeSet::from([a, b]);
        divided.retain(|other| {
            let apart = other.is_disjoint(&pieces);
            if !apart {
                pieces.extend(other);
            }
            apart
        });
        divided.push(pieces);
    }
    let pieces = match divided.as_slice() {
        [] => return Err("its stored shape shows no flat face divided along the splitting plane, and the source names its split faces only by an index; that is not supported yet".to_owned()),
        [pieces] => pieces,
        _ => return Err(SEVERAL.to_owned()),
    };
    let mut found = None;
    for face in pieces.iter().filter_map(|index| faces.get(*index)) {
        let Surface::Flat { normal: up, .. } = face.surface else {
            return Err(UNREAD.to_owned());
        };
        let edges = face
            .edges
            .iter()
            .map(|id| {
                let row = ctx.row("edges", id).ok_or(UNREAD)?;
                resolved_edge(row, ctx).map_err(|_| {
                    "a piece of its split face has a boundary other than lines and circles, which is not supported yet".to_owned()
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        if !on_one_side(&edges, origin, normal) {
            return Err("a piece of its split face reaches across the splitting plane in the stored shape; that is not supported yet".to_owned());
        }
        if found.is_none() {
            found = Some(outline_interior(&edges, up)?);
        }
    }
    found.ok_or_else(|| UNREAD.to_owned())
}

fn face<'a>(row: &'a Value, ctx: &Context<'a>) -> Option<Face<'a>> {
    let geometry = ctx
        .row("surfaces", row.get("surface")?.as_str()?)?
        .pointer("/geometry/value")?;
    let surface = match geometry.get("kind")?.as_str()? {
        "plane" => Surface::Flat {
            origin: v3(geometry.get("origin"))?,
            normal: v3(geometry.get("normal")).and_then(unit)?,
        },
        other => Surface::Curved(other),
    };
    let boundary = row.get("loops")?;
    let loops: Vec<&Value> = match boundary.get("kind")?.as_str()? {
        "unspecified" => boundary.get("loops")?.as_array()?.iter().collect(),
        "classified" => std::iter::once(boundary.get("outer")?)
            .chain(boundary.get("inner")?.as_array()?)
            .collect(),
        // The source states only some of the loops.
        _ => return None,
    };
    let mut edges = Vec::new();
    for id in loops {
        // A loop that is one vertex has no coedges and bounds nothing.
        let Some(coedges) = ctx
            .row("loops", id.as_str()?)?
            .pointer("/boundary/coedges")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for id in coedges {
            edges.push(ctx.row("coedges", id.as_str()?)?.get("edge")?.as_str()?);
        }
        if edges.len() > EDGES {
            return None;
        }
    }
    Some(Face { surface, edges })
}

/// Whether two faces can be parts of one surface. Two curved ones of the same kind count, so
/// that a doubt about them refuses the split.
fn one_surface(a: &Surface, b: &Surface) -> bool {
    match (a, b) {
        (
            Surface::Flat { origin, normal },
            Surface::Flat {
                origin: other,
                normal: along,
            },
        ) => parallel(*normal, *along) && dot(sub(*origin, *other), *along).abs() <= ON_PLANE,
        (Surface::Curved(a), Surface::Curved(b)) => a == b,
        _ => false,
    }
}

fn parallel(a: V3, b: V3) -> bool {
    norm(cross(a, b)) <= SAME_DIRECTION
}

/// Whether a stored edge lies on the plane. One that is no line or circle counts when its ends
/// do, and one without ends always, so that a doubt refuses the split.
fn lies_on(row: &Value, origin: V3, normal: V3, ctx: &Context) -> bool {
    let off = |p: V3| dot(sub(p, origin), normal).abs() > ON_PLANE;
    match resolved_edge(row, ctx) {
        Ok(edge) => reach(&edge, origin, normal)
            .iter()
            .all(|d| d.abs() <= ON_PLANE),
        Err(_) => ["start", "end"].iter().all(|end| {
            row.get("ends")
                .and_then(|ends| ends.get(*end))
                .and_then(Value::as_str)
                .and_then(|id| ctx.row("vertices", id))
                .and_then(|row| row.get("point"))
                .and_then(Value::as_str)
                .and_then(|id| ctx.row("points", id))
                .and_then(|row| v3(row.get("position")))
                .is_none_or(|p| !off(p))
        }),
    }
}

/// The signed distances from the plane that bound an edge: its ends, and where a circle or an
/// arc reaches farthest to either side.
fn reach(edge: &Edge, origin: V3, normal: V3) -> Vec<f64> {
    let height = |p: V3| dot(sub(p, origin), normal);
    let (start, end) = edge.ends();
    let mut out = vec![height(start), height(end)];
    if let Edge::Arc {
        center,
        radius,
        axis,
        ..
    }
    | Edge::Circle {
        center,
        radius,
        axis,
        ..
    } = edge
    {
        // The normal's part in the circle's plane; none when the circle is parallel to it.
        if let Some(out_most) =
            unit(sub(normal, scale(*axis, dot(normal, *axis)))).filter(|_| !parallel(*axis, normal))
        {
            for sign in [1.0, -1.0] {
                let p = super::add(*center, scale(out_most, sign * radius));
                if within_turn(edge, *center, *axis, p) {
                    out.push(height(p));
                }
            }
        }
    }
    out
}

fn on_one_side(edges: &[Edge], origin: V3, normal: V3) -> bool {
    let reached: Vec<f64> = edges
        .iter()
        .flat_map(|edge| reach(edge, origin, normal))
        .collect();
    reached.iter().all(|d| *d >= -ON_PLANE) || reached.iter().all(|d| *d <= ON_PLANE)
}

#[cfg(test)]
mod tests;
